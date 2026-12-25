//! Exactly identified compiled input (`P10A-S008`).
//!
//! The keyed compiled payload addresses a release, a bend or an expression by `(slot, key)`,
//! newest first, so two equal-key notes whose lifetimes cross cannot be lowered faithfully
//! through it. This family is added **beside** it: every note edge carries an
//! [`ExactNoteReference`], and the edge pairs with the one note its reference opened.
//!
//! # One authority, one admission, one publication
//!
//! Nothing here is a second lifecycle. Pairing, `SameNote`/`Oldest` victim selection, fade
//! displacement, tail commitment and steal accounting are the shared `OpenNotes` book with
//! the reference in its address predicate, walked by the same commit body the keyed stamping
//! uses. Victim selection is the policy's and never reads a reference. Preparation produces
//! an ordinary [`CompiledEventScheduler`] with `Compiled` provenance, publishing through the
//! stream's one arbiter on the existing hot path; no reference reaches the audio thread,
//! [`EventPayload`](crate::render::EventPayload) or any mixed payload.
//!
//! # References are transient labels
//!
//! A reference names a note inside one admitted stream and nothing else. It is not a project
//! identity, not a minted `NoteIdentity` — stamping still mints those from the producer's
//! range — and never a seed: its value reaches no output, so two streams that differ only in
//! their labels render the same samples. An [`ExactNoteIssuer`] is the one source of
//! references for a stream: the merged builder that assigns them for every track and
//! placement holds one issuer, so independent sources cannot alias. An issuer never reuses
//! a reference and refuses rather than wraps when its space is spent, as the process-wide
//! issuer space does.
//!
//! # Whole-artifact admission
//!
//! [`AdmittedExactCompiledStream::admit`] decides the reference lifecycle over the complete
//! list before anything is placed: every reference comes from the stream's issuer, opens
//! once, is named with its note-on's slot and key, is released at most once and only after
//! it opened. Updates after the source release are refused, including while its displaced
//! tail still reserves the voice: displacing such an update would orphan it after release.
//! It then runs the commit walk itself against a fresh copy of the plan's identity
//! partition, relative to the first plan position, so a release dropped
//! after a steal, an update after a note has ended, an over-full producer and a steal
//! expansion over the share are judged by the rule preparation stamps with.
//!
//! # Capabilities, explicitly
//!
//! Supported: admission, exclusive preparation through
//! [`CompiledEventScheduler::prepare_exact`] at an anchor no later than the stream's first
//! position, and ordinary seek candidates through [`StreamControl::plan_exact_activation`].
//! The latter derives history and suffix from the full admitted exact stream, retaining
//! exact references through pairing before publishing ordinary stamped identities.
//!
//! [`crate::looping::CompiledLoopStream::prepare_exact`] separately prepares a bounded
//! exclusive repeating owner. It resolves references into the existing loop tokens during
//! preparation, while each actual pass mints fresh runtime note identities. It retains the
//! loop owner's profile, storage, density and no-stealing requirements.
//!
//! Mixed target admission accepts the original exact stream through
//! [`crate::host::mixed_targets::MixedTargetAdmission::admit_exact`]. Shared cold pairing
//! resolves references to the existing mixed tokens; seeks and fixed-content loops omit
//! crossing releases while preserving live ownership. Compatible continuation refuses
//! exact input until reference-pairing equivalence has an explicit proof.
//!
//! **Excluded by type**, never converted to keyed input: an exact stream is not an
//! [`AdmittedCompiledStream`](super::AdmittedCompiledStream), so it cannot be a
//! continuation witness or input to `stamp_compiled`,
//! `stamp_into` or offline rendering. Direct scheduler `prepare_exact` still refuses a
//! position before its anchor; use exact activation for a seek after preparing the existing
//! schedule. Keyed and exact activations can replace either running schedule; ADR-0050's
//! boundary release ends old notes, and the candidate retains its own address family.
//! With `simulated-ingress`, `SessionControl::prepare_exact` retains that family through
//! the existing owning Play/Stop handoff and stopped/running reset replacement. Running
//! exact replacement requires `Reset`; it cannot acquire a keyed continuation witness.
//! Its fade acknowledgement and cold collector retain the actual outgoing owners.
//! Ordinary activation loop requests are still refused by the runtime offer under ADR-0055;
//! use the separate exclusive loop owner for wrapping. Pass-varying authored content remains
//! outside this fixed admitted list.

use thiserror::Error;

use super::{CompiledEventScheduler, NoteAddress, SchedulePrepareError, StampPayload, StampSource};
use crate::admit::{AdmissionError, admit_linear};
use crate::plan::{CompiledPlan, PlanId};
use crate::stream::StreamControl;
use crate::time::{PlanPosition, SampleTime, StreamEpoch};

pub mod notes;

mod storage;
use crate::schedule::{ScheduleEventCount, ScheduleStorageError, storage as arrays};
pub use storage::ExactAdmissionStorageQuote;

/// Which issuer an exact reference came from.
///
/// Issued strictly increasing and never reused within a process, refusing on exhaustion
/// rather than wrapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ExactIssuerId(u64);

impl ExactIssuerId {
    /// The raw identity, for a report.
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for ExactIssuerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "exact issuer {}", self.0)
    }
}

static NEXT_EXACT_ISSUER_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Issue the next issuer identity, or `None` once the space is spent.
///
/// `try_update` leaves the counter at its ceiling, so every later call refuses too; a
/// `fetch_add` would wrap and reissue. `Relaxed` is sufficient: the identities must differ,
/// not order anything.
fn issue_exact_issuer_id_from(counter: &std::sync::atomic::AtomicU64) -> Option<ExactIssuerId> {
    use std::sync::atomic::Ordering::Relaxed;
    counter
        .try_update(Relaxed, Relaxed, |id| id.checked_add(1))
        .ok()
        .map(ExactIssuerId)
}

/// A transient label for one note in one admitted exact stream.
///
/// Constructed only by an [`ExactNoteIssuer`]. Its value is a label: it decides which note
/// an edge pairs with, and nothing it holds reaches a stamped event, a rendered sample or a
/// seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ExactNoteReference {
    issuer: ExactIssuerId,
    ordinal: u64,
}

impl ExactNoteReference {
    /// The issuer that issued it.
    pub const fn issuer(self) -> ExactIssuerId {
        self.issuer
    }
}

/// The one source of exact references for a stream.
///
/// Deliberately neither `Clone` nor `Default`: two copies of one issuer would issue one
/// reference twice, which is the aliasing its existence prevents.
#[derive(Debug)]
#[must_use]
pub struct ExactNoteIssuer {
    id: ExactIssuerId,
    next: u64,
}

impl ExactNoteIssuer {
    /// A fresh issuer with its own process-unique identity.
    pub fn new() -> Result<Self, ExactReferenceError> {
        let id = issue_exact_issuer_id_from(&NEXT_EXACT_ISSUER_ID)
            .ok_or(ExactReferenceError::IssuerSpaceExhausted)?;
        Ok(Self { id, next: 0 })
    }

    /// This issuer's identity.
    pub const fn id(&self) -> ExactIssuerId {
        self.id
    }

    /// Issue the next reference, never reusing one.
    ///
    /// Refuses permanently once the space is spent: the counter stays at its ceiling rather
    /// than wrapping onto references already in use.
    pub fn issue(&mut self) -> Result<ExactNoteReference, ExactReferenceError> {
        let following = self
            .next
            .checked_add(1)
            .ok_or(ExactReferenceError::ReferencesExhausted { issuer: self.id })?;
        let reference = ExactNoteReference {
            issuer: self.id,
            ordinal: self.next,
        };
        self.next = following;
        Ok(reference)
    }

    /// An issuer whose next ordinal is `next`, to reach exhaustion without spending it.
    #[cfg(test)]
    pub(crate) fn with_next_for_test(next: u64) -> Self {
        let mut issuer = Self::new().expect("a test issuer identity");
        issuer.next = next;
        issuer
    }
}

/// Why an exact reference could not be issued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ExactReferenceError {
    /// The process has issued every issuer identity it can.
    #[error("the exact-reference issuer space is spent")]
    IssuerSpaceExhausted,
    /// This issuer has issued every reference it can.
    #[error("{issuer} has issued every reference it can")]
    ReferencesExhausted {
        /// The exhausted issuer.
        issuer: ExactIssuerId,
    },
}

/// What an exact compiled event does, before preparation stamps it.
///
/// The counterpart of [`CompiledPayload`](super::CompiledPayload) with every note edge
/// carrying the reference of the note it names. Release, bend and expression keep the slot
/// and key as well: the slot is what the plan check reads, and admission refuses an edge
/// whose slot or key differs from its note-on's rather than letting either decide pairing.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum ExactCompiledPayload {
    /// Replace a declared controller source's base layer, preserving automation beneath it.
    Controller(crate::controller::ControllerChange),
    /// Set one compiled parameter slot.
    SetParameter {
        /// Which compiled parameter.
        slot: crate::plan::ParameterSlot,
        /// The new value.
        value: crate::quantities::ParameterValue,
    },
    /// Play one compiled node, as the note `note` names.
    NoteOn {
        /// Which node is played.
        slot: crate::plan::NoteSlot,
        /// The keyboard position the note names, per `SOUND-INV-021`.
        key: crate::quantities::MidiNote,
        /// How hard it was struck.
        velocity: crate::quantities::Velocity,
        /// The reference this note is opened under.
        note: ExactNoteReference,
        /// Prepared per-note glide and vibrato coefficients.
        articulation: crate::articulation::PreparedVoiceArticulation,
    },
    /// Release exactly the note `note` opened.
    NoteOff {
        /// The node its note-on played.
        slot: crate::plan::NoteSlot,
        /// The key its note-on carried.
        key: crate::quantities::MidiNote,
        /// The note released.
        note: ExactNoteReference,
    },
    /// A typed per-note source update for exactly the note `note` opened.
    Expression {
        /// The node its note-on played.
        slot: crate::plan::NoteSlot,
        /// The key its note-on carried.
        key: crate::quantities::MidiNote,
        /// The note updated.
        note: ExactNoteReference,
        /// The validated expression magnitude.
        expression: crate::controller::NoteExpression,
    },
    /// Bend exactly the note `note` opened by an offset in cents.
    Bend {
        /// The node its note-on played.
        slot: crate::plan::NoteSlot,
        /// The key its note-on carried.
        key: crate::quantities::MidiNote,
        /// The note bent.
        note: ExactNoteReference,
        /// The offset from the frequency the key resolves to.
        cents: crate::quantities::Cents,
    },
}

impl ExactCompiledPayload {
    /// The plan that issued the event's slot.
    const fn plan(self) -> PlanId {
        match self {
            Self::Controller(change) => change.slot().parameter().plan(),
            Self::SetParameter { slot, .. } => slot.plan(),
            Self::NoteOn { slot, .. }
            | Self::NoteOff { slot, .. }
            | Self::Expression { slot, .. }
            | Self::Bend { slot, .. } => slot.plan(),
        }
    }

    /// The note a note edge names, with the slot and key it names it by.
    const fn note(
        self,
    ) -> Option<(
        ExactNoteReference,
        crate::plan::NoteSlot,
        crate::quantities::MidiNote,
    )> {
        match self {
            Self::Controller(_) | Self::SetParameter { .. } => None,
            Self::NoteOn {
                slot, key, note, ..
            }
            | Self::NoteOff { slot, key, note }
            | Self::Expression {
                slot, key, note, ..
            }
            | Self::Bend {
                slot, key, note, ..
            } => Some((note, slot, key)),
        }
    }

    /// The payload as the commit walk reads it, with each note edge's exact address.
    pub(crate) const fn addressed(self) -> StampPayload {
        const fn exact(
            slot: crate::plan::NoteSlot,
            key: crate::quantities::MidiNote,
            note: ExactNoteReference,
        ) -> NoteAddress {
            NoteAddress {
                slot,
                key,
                reference: Some(note),
            }
        }
        match self {
            Self::Controller(change) => StampPayload::Controller(change),
            Self::SetParameter { slot, value } => StampPayload::SetParameter { slot, value },
            Self::NoteOn {
                slot,
                key,
                velocity,
                note,
                articulation,
            } => StampPayload::NoteOn {
                note: exact(slot, key, note),
                velocity,
                articulation,
            },
            Self::NoteOff { slot, key, note } => StampPayload::NoteOff {
                note: exact(slot, key, note),
            },
            Self::Expression {
                slot,
                key,
                note,
                expression,
            } => StampPayload::Expression {
                note: exact(slot, key, note),
                expression,
            },
            Self::Bend {
                slot,
                key,
                note,
                cents,
            } => StampPayload::Bend {
                note: exact(slot, key, note),
                cents,
            },
        }
    }
}

/// One exact compiled event in **plan** time, carrying no anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ExactPlanEvent {
    position: PlanPosition,
    payload: ExactCompiledPayload,
}

impl ExactPlanEvent {
    /// An event at a position in the plan.
    pub const fn new(position: PlanPosition, payload: ExactCompiledPayload) -> Self {
        Self { position, payload }
    }

    /// Where in the plan the event happens.
    pub const fn position(self) -> PlanPosition {
        self.position
    }

    /// What the event does.
    pub const fn payload(self) -> ExactCompiledPayload {
        self.payload
    }
}

/// Why an exact compiled stream was not admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ExactCompiledStreamError {
    #[error(transparent)]
    Storage(#[from] ScheduleStorageError),
    #[error("exact compiled event {event_index} writes note-context trigger {slot:?}")]
    NoteContextWrite {
        event_index: usize,
        slot: crate::plan::ParameterSlot,
    },
    /// The stream is not monotone in plan time.
    #[error(
        "exact compiled event {event_index} at {position} precedes the previous event at \
         {previous}"
    )]
    EventsOutOfOrder {
        /// Position in the supplied event list.
        event_index: usize,
        /// The preceding event's position.
        previous: PlanPosition,
        /// The rejected event's position.
        position: PlanPosition,
    },
    /// An event carries a slot resolved against a different plan.
    #[error(
        "exact compiled event {event_index} carries a slot from {actual}, but the stream is \
         {expected}"
    )]
    ForeignPlan {
        /// Position in the supplied event list.
        event_index: usize,
        /// The plan being admitted against.
        expected: PlanId,
        /// The plan that issued the event's slot.
        actual: PlanId,
    },
    /// A note edge carries a reference another issuer issued.
    #[error(
        "exact compiled event {event_index} carries a reference from {actual}, but the stream \
         is issued by {expected}"
    )]
    ForeignReference {
        /// Position in the supplied event list.
        event_index: usize,
        /// The stream's issuer.
        expected: ExactIssuerId,
        /// The issuer of the event's reference.
        actual: ExactIssuerId,
    },
    /// A note-on opens a reference an earlier note-on already opened.
    #[error(
        "exact compiled event {event_index} opens the reference event {note_on_index} \
         already opened"
    )]
    DuplicateNoteOn {
        /// Position in the supplied event list.
        event_index: usize,
        /// The note-on that first opened it.
        note_on_index: usize,
    },
    /// An already articulated monophonic producer cannot open two simultaneous notes.
    #[error("exact event {event_index} overlaps the articulated note opened at {note_on_index}")]
    OverlappingPhrase {
        /// Position of the second attack.
        event_index: usize,
        /// Position of the still-open attack.
        note_on_index: usize,
    },
    /// A release or per-note event names a reference no earlier note-on opened.
    #[error("exact compiled event {event_index} names a reference no earlier note-on opened")]
    UnknownReference {
        /// Position in the supplied event list.
        event_index: usize,
    },
    /// A release or per-note event names its note with another slot or key.
    #[error(
        "exact compiled event {event_index} names its note by a slot or key other than its \
         note-on at event {note_on_index}"
    )]
    AddressMismatch {
        /// Position in the supplied event list.
        event_index: usize,
        /// The note-on the reference names.
        note_on_index: usize,
    },
    /// A release names a note an earlier release already released.
    #[error(
        "exact compiled event {event_index} releases the note event {first_release_index} \
         already released"
    )]
    DuplicateRelease {
        /// Position in the supplied event list.
        event_index: usize,
        /// The first release of the note.
        first_release_index: usize,
    },
    /// Some `Q`-frame window holds more events than the compiled share admits.
    #[error("the exact compiled stream is over its share: {0}")]
    Window(#[from] AdmissionError),
    /// The plan's identity partition could not be built for the lifecycle walk.
    #[error("the exact stream's identity partition could not be built: {0}")]
    Partition(crate::identity::IdentityError),
    /// The lifecycle refused the stream at relative plan positions, by the rule preparation stamps
    /// with: an update after its note ended, a note with no producer, an over-full producer,
    /// a steal past the clock or a steal expansion over the share.
    #[error("the exact stream's note lifecycle refuses: {0}")]
    Lifecycle(SchedulePrepareError),
}

/// An exact compiled stream whose references and lifecycle were proven over the whole list.
///
/// The exact counterpart of [`AdmittedCompiledStream`](super::AdmittedCompiledStream), and a
/// separate type on purpose: nothing that accepts the keyed type accepts this one, so no
/// keyed walk can reinterpret an exact list. It is stored apart from keyed streams, so the
/// keyed event size is unchanged. The exclusive loop owner consumes exact input only during
/// preparation and charges its retained normalized templates and runtime storage by their
/// actual sizes; exact reference labels do not enter those templates.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct AdmittedExactCompiledStream {
    plan: PlanId,
    issuer: ExactIssuerId,
    events: Vec<ExactPlanEvent>,
}

/// Where each reference stands in the admission walk.
struct Lifetime {
    note_on_index: usize,
    slot: crate::plan::NoteSlot,
    key: crate::quantities::MidiNote,
    released: Option<usize>,
}

/// An exact plan event read relative to the first event, for admission's lifecycle walk.
///
/// The walk's verdict depends only on distances between positions, which placement at any
/// anchor preserves, and its steal-expansion check is phase-independent. Only a fade that
/// would end past the last representable sample can still differ, and preparation refuses
/// that with nothing committed.
#[derive(Clone, Copy)]
struct AtPlanTime {
    event: ExactPlanEvent,
    origin: PlanPosition,
}

impl StampSource for AtPlanTime {
    fn stamp_time(self) -> SampleTime {
        // Admission has already proved monotone positions, so every event is at or
        // after the first. The minimum relative placement avoids rejecting a valid
        // engine placement solely because the authored plan coordinates are large.
        SampleTime::new(self.event.position().as_u64() - self.origin.as_u64())
    }

    fn stamp_payload(self) -> StampPayload {
        self.event.payload().addressed()
    }
}

impl AdmittedExactCompiledStream {
    /// Admit `events` as `plan`'s exact compiled stream, issued by `issuer`.
    ///
    /// Refuses before anything is placed or minted: order and plan as the keyed admission
    /// does; then over the **whole** list every reference's issuer, a single note-on per
    /// reference, the note-on's slot and key on every later edge, release only after the
    /// note-on and at most once; the sliding-window share; and finally the commit walk at
    /// relative plan positions against a fresh partition, so no later partial walk can judge a
    /// reference by a different rule.
    pub fn admit(
        plan: &CompiledPlan,
        issuer: &ExactNoteIssuer,
        events: &[ExactPlanEvent],
    ) -> Result<Self, ExactCompiledStreamError> {
        let expected = plan.id();
        let issued_by = issuer.id();
        let mut previous: Option<PlanPosition> = None;
        let _quote =
            ExactAdmissionStorageQuote::for_plan(plan, ScheduleEventCount::new(events.len()))?;
        let mut positions = arrays::reserve(events.len(), "exact positions")?;
        let mut lifetimes: Vec<storage::LifetimeEntry> =
            arrays::reserve(events.len(), "exact lifetimes")?;

        for (event_index, event) in events.iter().copied().enumerate() {
            if let Some(previous) = previous
                && event.position() < previous
            {
                return Err(ExactCompiledStreamError::EventsOutOfOrder {
                    event_index,
                    previous,
                    position: event.position(),
                });
            }
            previous = Some(event.position());

            let actual = event.payload().plan();
            if actual != expected {
                return Err(ExactCompiledStreamError::ForeignPlan {
                    event_index,
                    expected,
                    actual,
                });
            }

            let forbidden = match event.payload().addressed() {
                StampPayload::SetParameter { slot, value } => plan
                    .parameter_targets()
                    .get(slot.index())
                    .is_some_and(|target| {
                        target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                            && value != crate::quantities::ParameterValue::ZERO
                    })
                    .then_some(slot),
                StampPayload::Controller(change) => {
                    let slot = change.slot().parameter();
                    plan.parameter_targets()
                        .get(slot.index())
                        .is_some_and(|target| {
                            target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                        })
                        .then_some(slot)
                }
                _ => None,
            };
            if let Some(slot) = forbidden {
                return Err(ExactCompiledStreamError::NoteContextWrite { event_index, slot });
            }
            if let Some((note, slot, key)) = event.payload().note() {
                if note.issuer() != issued_by {
                    return Err(ExactCompiledStreamError::ForeignReference {
                        event_index,
                        expected: issued_by,
                        actual: note.issuer(),
                    });
                }
                if matches!(event.payload(), ExactCompiledPayload::NoteOn { .. }) {
                    let position = match lifetimes
                        .binary_search_by(|entry| storage::reference_cmp(entry.reference, note))
                    {
                        Ok(position) => {
                            let first = lifetimes
                                .get(position)
                                .ok_or(ScheduleStorageError::Capacity("exact lifetime lookup"))?;
                            return Err(ExactCompiledStreamError::DuplicateNoteOn {
                                event_index,
                                note_on_index: first.lifetime.note_on_index,
                            });
                        }
                        Err(position) => position,
                    };
                    if plan.note_targets().get(slot.index()).is_some_and(|target| {
                        target.articulation != notes::Articulation::Polyphonic
                    }) && let Some(open) = lifetimes.iter().find(|entry| {
                        plan.same_phrase_scope(entry.lifetime.slot, slot)
                            && entry.lifetime.released.is_none()
                    }) {
                        return Err(ExactCompiledStreamError::OverlappingPhrase {
                            event_index,
                            note_on_index: open.lifetime.note_on_index,
                        });
                    }
                    storage::insert(
                        &mut lifetimes,
                        position,
                        storage::LifetimeEntry {
                            reference: note,
                            lifetime: Lifetime {
                                note_on_index: event_index,
                                slot,
                                key,
                                released: None,
                            },
                        },
                        "exact lifetimes",
                    )?;
                } else {
                    let position = lifetimes
                        .binary_search_by(|entry| storage::reference_cmp(entry.reference, note))
                        .map_err(|_| ExactCompiledStreamError::UnknownReference { event_index })?;
                    let lifetime = &mut lifetimes
                        .get_mut(position)
                        .ok_or(ScheduleStorageError::Capacity("exact lifetime lookup"))?
                        .lifetime;
                    if lifetime.slot != slot || lifetime.key != key {
                        return Err(ExactCompiledStreamError::AddressMismatch {
                            event_index,
                            note_on_index: lifetime.note_on_index,
                        });
                    }
                    if matches!(event.payload(), ExactCompiledPayload::NoteOff { .. }) {
                        if let Some(first_release_index) = lifetime.released {
                            return Err(ExactCompiledStreamError::DuplicateRelease {
                                event_index,
                                first_release_index,
                            });
                        }
                        lifetime.released = Some(event_index);
                    } else if lifetime.released.is_some() {
                        // A displaced release keeps the voice reserved, not the source
                        // note open. Displacing a later update by the same fade would
                        // place it after the rendered release and silently orphan it.
                        return Err(ExactCompiledStreamError::Lifecycle(
                            SchedulePrepareError::UnmatchedExpression { event_index },
                        ));
                    }
                }
            }
            arrays::push(&mut positions, event.position(), "exact positions")?;
        }

        admit_linear(&positions, plan.compiled_event_share())?;

        // The lifecycle, by the commit body itself rather than a description of it. A fresh
        // partition is what a first schedule stamps against; its stamped output is
        // discarded, so the epoch it carries names nothing.
        let mut partition = crate::identity::IdentityTable::from_admitted_plan(plan)
            .map_err(ExactCompiledStreamError::Partition)?;
        let origin = events.first().map_or(PlanPosition::ZERO, |e| e.position());
        let mut walk = arrays::reserve(events.len(), "exact relative walk")?;
        for event in events.iter().copied() {
            arrays::push(
                &mut walk,
                AtPlanTime { event, origin },
                "exact relative walk",
            )?;
        }
        super::commit(&mut partition, plan, StreamEpoch::from_raw(0), &walk)
            .map_err(ExactCompiledStreamError::Lifecycle)?;

        let mut retained = arrays::reserve(events.len(), "exact retained events")?;
        for event in events.iter().copied() {
            arrays::push(&mut retained, event, "exact retained events")?;
        }
        Ok(Self {
            plan: expected,
            issuer: issued_by,
            events: retained,
        })
    }

    /// Actual retained event-array capacity, excluding the inline owner.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, ScheduleStorageError> {
        arrays::bytes::<ExactPlanEvent>(self.events.capacity())
    }

    /// Copy this already-admitted immutable stream under the caller's backing
    /// entitlement. Plan, issuer and exact references remain unchanged.
    pub fn try_copy(&self) -> Result<Self, ScheduleStorageError> {
        let mut events = arrays::reserve(self.events.len(), "exact stream copy")?;
        for event in &self.events {
            arrays::push(&mut events, *event, "exact stream copy")?;
        }
        Ok(Self {
            plan: self.plan,
            issuer: self.issuer,
            events,
        })
    }

    /// Keep only the admitted prefix before an exclusive loop end.
    ///
    /// Every retained edge keeps its earlier on, issuer and complete address.
    /// Removing a suffix cannot add a reference, density or capacity violation;
    /// leaving notes open is already permitted by exact admission. This consumes
    /// preparation input and never changes a caller's separately retained clone.
    pub(crate) fn prefix_before(mut self, end: PlanPosition) -> Self {
        let count = self.events.partition_point(|event| event.position() < end);
        self.events.truncate(count);
        self
    }

    /// The plan this stream was admitted against.
    pub const fn plan(&self) -> PlanId {
        self.plan
    }

    /// The issuer whose references the stream carries.
    pub const fn issuer(&self) -> ExactIssuerId {
        self.issuer
    }

    /// The admitted events, in ascending plan order.
    pub fn events(&self) -> &[ExactPlanEvent] {
        &self.events
    }
}

/// An exact event placed at an engine time, for preparation's commit walk.
#[derive(Clone, Copy)]
struct PlacedExactEvent {
    time: SampleTime,
    payload: ExactCompiledPayload,
}

impl StampSource for PlacedExactEvent {
    fn stamp_time(self) -> SampleTime {
        self.time
    }

    fn stamp_payload(self) -> StampPayload {
        self.payload.addressed()
    }
}

#[cfg(feature = "simulated-ingress")]
pub(crate) fn scheduler_placement_backing(
    count: ScheduleEventCount,
) -> Result<crate::quantities::PreparedBytes, ScheduleStorageError> {
    arrays::bytes::<PlacedExactEvent>(count.get())
}

impl CompiledEventScheduler {
    /// Place an admitted exact stream at the transport's anchor and stamp it.
    ///
    /// The exact counterpart of [`Self::prepare`], with the same refusals in the same order
    /// — a foreign stream, a position before the anchor or unrepresentable, an existing
    /// schedule, an outstanding candidate, a minter refusal — and the same commit-or-discard
    /// copy, so a refused preparation leaves the minter as it found it. The result is an
    /// ordinary schedule: it renders, publishes and counts steal drops exactly as a keyed
    /// one does, because after stamping it is one.
    pub fn prepare_exact(
        control: &mut StreamControl,
        stream: &AdmittedExactCompiledStream,
    ) -> Result<Self, SchedulePrepareError> {
        let expected = control.plan_id();
        if stream.plan() != expected {
            return Err(SchedulePrepareError::ForeignStream {
                expected,
                actual: stream.plan(),
            });
        }

        let anchor = control.anchor();
        let mut placed = arrays::reserve(stream.events().len(), "exact scheduler placement")?;
        for (event_index, event) in stream.events().iter().copied().enumerate() {
            let time = super::locate_admitted(anchor, event_index, event.position())?;
            arrays::push(
                &mut placed,
                PlacedExactEvent {
                    time,
                    payload: event.payload(),
                },
                "exact scheduler placement",
            )?;
        }

        Self::from_stamping(control, |control| {
            super::stamp_against_control(control, |minter, plan, epoch| {
                super::commit(minter, plan, epoch, &placed)
            })
        })
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "mixed-transfer-rehearsal")]
impl AdmittedExactCompiledStream {
    pub(crate) fn owned_heap_bytes(&self) -> Option<crate::quantities::PreparedBytes> {
        let bytes = self
            .events
            .capacity()
            .checked_mul(size_of::<ExactPlanEvent>())?;
        Some(crate::quantities::PreparedBytes::measured(
            u64::try_from(bytes).ok()?,
        ))
    }
}

#[cfg(test)]
mod storage_original;
#[cfg(test)]
mod storage_tests;
