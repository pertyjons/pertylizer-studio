//! Compiled-event scheduling at the renderer's engine-time boundary.
//!
//! Phase 3 starts here, deliberately on the engine side of ADR-0022. A compiled event
//! already carries the current epoch's [`SampleTime`] once it is placed; this module does
//! not observe a host clock, compensate latency, or assign `Hardware`/`Arrival` provenance.
//!
//! # Admission happens before preparation, in plan time
//!
//! A compiled stream is admitted as [`AdmittedCompiledStream`], from [`PlanEvent`]s that
//! carry no anchor at all, and preparation consumes that admitted value rather than
//! deciding for itself whether the stream fits. The reason is ADR-0046 clause 4: which
//! quantum a frame belongs to depends on where the stream was anchored, so a per-absolute-
//! quantum count answers the wrong question and admits a plan that faults at publication
//! after an ordinary seek. Admission slides a `Q`-frame window instead, which is the worst
//! case over all `Q` anchor phases, and it does so in plan time — where a position exists
//! before any anchor does.
//!
//! Preparation then places every admitted position at the transport's anchor, pairs and
//! stamps, and allocates the stamped list. The admitted all-phase density proof is
//! retained; group lifetimes use the same rule in admission and stamping, while
//! the minter checks actual remaining identity generations. The
//! [`CompiledEventScheduler::render`] path advances a cursor over that storage and
//! **publishes** the due span through ADR-0046's arbiter — it does not hand the renderer a
//! borrowed slice, which would make clause 2's "the only normal path that constructs
//! renderer input" false for this producer. Its source lives in `schedule/hot.rs` so the
//! real-time purity test scans it alongside the renderer, the arbiter and node kernels.

mod articulation;
pub(crate) mod storage;

/// Refusal while resolving physical keyed input to the plan's note allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PhraseError {
    #[error(transparent)]
    Storage(#[from] ScheduleStorageError),
    #[error("event {event_index} addresses a key that is not held on {slot:?}: {key:?}")]
    Unmatched {
        event_index: usize,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    },
}

pub use storage::{ScheduleEventCount, ScheduleStorageError, ScheduleStorageQuote};
pub(crate) mod groups;
pub use groups::{CompiledAdmissionStorageQuote, GroupedLifetimeFault};

use thiserror::Error;

use crate::admit::{AdmissionError, admit_linear};
use crate::plan::{CompiledPlan, PlanId};
use crate::quantities::EventCount;
use crate::render::{EventEnvelope, EventPayload, NoteEdge, TimedEvent};
use crate::stream::StreamControl;
use crate::time::{Located, PlanPosition, SampleTime, StreamAnchor, StreamEpoch, TimeSource};

/// Internal minter operations used by off-thread stamping. A mixed owner does not
/// stamp: its audio half mints compiled occurrences from pairing tokens.
pub(crate) trait StampMinter {
    fn table_id(&self) -> crate::identity::TableId;
    fn mint_keyed(
        &mut self,
        producer: crate::identity::ProducerId,
        note: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Result<crate::identity::NoteIdentity, crate::identity::IdentityError>;
    fn release(&mut self, identity: crate::identity::NoteIdentity) -> crate::identity::Resolution;
}

impl StampMinter for crate::identity::IdentityTable {
    fn table_id(&self) -> crate::identity::TableId {
        self.id()
    }

    fn mint_keyed(
        &mut self,
        producer: crate::identity::ProducerId,
        note: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Result<crate::identity::NoteIdentity, crate::identity::IdentityError> {
        Self::mint_keyed(self, producer, note, key)
    }

    fn release(&mut self, identity: crate::identity::NoteIdentity) -> crate::identity::Resolution {
        Self::release(self, identity)
    }
}

/// One exact event produced by compiled plan time.
///
/// It has no epoch yet because preparation issues that identity. The prepared scheduler
/// stamps every event with the stream's epoch and `Compiled` provenance before the
/// audio thread starts.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct CompiledEvent {
    time: SampleTime,
    payload: CompiledPayload,
}

/// What a compiled event does, before preparation stamps it.
///
/// Distinct from [`EventPayload`] for the same reason [`CompiledEvent`] has no epoch:
/// preparation supplies what only it can. A note edge's **occurrence** is minted here, so a
/// compiled list names the node on both edges — that is how preparation pairs them — while
/// the stamped event names the node on the on edge alone, per `SOUND-INV-017`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum CompiledPayload {
    /// Replace a declared controller source's base layer, preserving automation beneath it.
    Controller(crate::controller::ControllerChange),
    /// Set one compiled parameter slot.
    SetParameter {
        /// Which compiled parameter.
        slot: crate::plan::ParameterSlot,
        /// The new value.
        value: crate::quantities::ParameterValue,
    },
    /// Play one compiled node.
    NoteOn {
        /// Which node is played.
        slot: crate::plan::NoteSlot,
        /// The keyboard position the note names, per `SOUND-INV-021`.
        key: crate::quantities::MidiNote,
        /// How hard it was struck.
        velocity: crate::quantities::Velocity,
    },
    /// Let go of the most recent unreleased note on one compiled node.
    ///
    /// The node is named so preparation can pair this with its note-on. It does **not**
    /// reach the stamped event: the occurrence carries the node from there on.
    NoteOff {
        /// Which node is released.
        slot: crate::plan::NoteSlot,
        /// The key the note-on carried. A release names the **newest** open note on the slot
        /// with this key — the rule the compiled stream always had, refined by the key: with
        /// several notes sounding on one played node (`P06-S001`), a release by slot alone
        /// ended whichever was opened last, which a test found ending the wrong voice. Two
        /// open notes with one key on one node keep the newest-first pairing they had.
        key: crate::quantities::MidiNote,
    },
    /// A typed per-note source update, paired with its live occurrence during preparation.
    Expression {
        /// Which played node owns the note.
        slot: crate::plan::NoteSlot,
        /// Its key, paired newest-first as a bend is.
        key: crate::quantities::MidiNote,
        /// The validated expression magnitude.
        expression: crate::controller::NoteExpression,
    },
    /// Bend the newest open note on one compiled node with this key by an offset in cents —
    /// `SOUND-INV-021`'s bend, addressed as a release is, since a compiled stream carries no
    /// identity. Resolved to the occurrence at preparation, like the release.
    Bend {
        /// Which node the note plays.
        slot: crate::plan::NoteSlot,
        /// The key its note-on carried.
        key: crate::quantities::MidiNote,
        /// The offset from the frequency the key resolves to.
        cents: crate::quantities::Cents,
    },
}

/// One compiled event in **plan** time.
///
/// It carries no anchor, and that is the point. ADR-0046 clause 4 admits a compiled stream
/// against every `Q` anchor phase, so the artifact admission judges has to exist before an
/// anchor is chosen — a list already placed at one anchor can only be judged at that one.
/// [`CompiledEvent`] is the same event after an anchor has placed it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct PlanEvent {
    position: PlanPosition,
    payload: CompiledPayload,
}

impl PlanEvent {
    /// An event at a position in the plan.
    pub const fn new(position: PlanPosition, payload: CompiledPayload) -> Self {
        Self { position, payload }
    }

    /// Where in the plan the event happens.
    pub const fn position(self) -> PlanPosition {
        self.position
    }

    /// What the event does.
    pub const fn payload(self) -> CompiledPayload {
        self.payload
    }
}

/// Why a compiled stream was not admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CompiledStreamError {
    #[error(transparent)]
    Phrase(#[from] PhraseError),
    #[error(transparent)]
    Storage(#[from] ScheduleStorageError),
    #[error("compiled event {event_index} violates its instrument source policy: {source}")]
    GroupIdentity {
        event_index: usize,
        source: crate::identity::IdentityError,
    },
    #[error("compiled event {event_index}: {fault}")]
    GroupedLifetime {
        event_index: usize,
        fault: GroupedLifetimeFault,
    },
    #[error("compiled event {event_index} writes a note-context-only trigger {slot:?}")]
    NoteContextWrite {
        event_index: usize,
        slot: crate::plan::ParameterSlot,
    },
    /// The stream is not monotone in plan time.
    ///
    /// Refused rather than sorted, for the reason preparation used to give: ADR-0023 has
    /// not selected a same-sample ordering policy, and admission must not invent one as a
    /// side effect. The window scan also *assumes* ascending input, so an unsorted list
    /// would be measured against windows that do not exist.
    #[error("compiled event {event_index} at {position} precedes the previous event at {previous}")]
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
        "compiled event {event_index} carries a slot from {actual}, but the stream is {expected}"
    )]
    ForeignPlan {
        /// Position in the supplied event list.
        event_index: usize,
        /// The plan being admitted against.
        expected: PlanId,
        /// The plan that issued the event's slot.
        actual: PlanId,
    },

    /// Some `Q`-frame window holds more events than the compiled share admits.
    ///
    /// Only [`AdmissionError::WindowOverShare`] is reachable here: a linear stream has no
    /// loop interval, so the four loop-shaped variants — the two malformed-interval ones,
    /// [`AdmissionError::LoopWindowOverShare`] and
    /// [`AdmissionError::LoopPolyphonyOverProducer`] — describe checks this path does not
    /// run. They are carried rather than flattened so that the loop half, when it arrives,
    /// reports through the same error.
    #[error("the compiled stream is over its share: {0}")]
    Window(#[from] AdmissionError),
}

/// A compiled stream proven to fit its producer's share at **every** anchor phase.
///
/// ADR-0046 clause 4 is the whole of this type. Admission slides a `Q`-frame window over
/// the plan positions and refuses a stream where any window holds more events than
/// `compiled_event_share`, which "is exactly the worst case over all `Q` integer anchor
/// phases". Once that passes, no anchor can produce a quantum over the share, so
/// preparation and publication have nothing left to decide about capacity.
///
/// **It is a value, not a check.** The distinction is what closes the hole a per-call check
/// leaves open: a caller could hand preparation a different event set at every anchor and
/// have each one judged on its own, which proves nothing about the stream. Preparation
/// accepts only this type, so the set it places is the set that was admitted.
///
/// Constructing one allocates and its cost scales with the stream, so it belongs off the
/// audio thread — the same rule ADR-0046 clause 4 states for the window scan itself.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct AdmittedCompiledStream {
    plan: PlanId,
    events: Vec<PlanEvent>,
}

impl AdmittedCompiledStream {
    /// Admit `events` as `plan`'s compiled stream.
    ///
    /// Three properties, each checked where it can be answered: ascending plan order, every
    /// slot belonging to `plan`, and the sliding-window bound above. The share is the
    /// **compiled producer's**, not `max_events_per_quantum`: ADR-0046 clause 1 partitions
    /// the cap across six producers, and clause 3 makes a compiled runtime miss a producer
    /// defect rather than a load condition, so a stream that would overrun its share has to
    /// be refused here — where a caller can still be told.
    pub fn admit(plan: &CompiledPlan, events: &[PlanEvent]) -> Result<Self, CompiledStreamError> {
        let _quote =
            CompiledAdmissionStorageQuote::for_plan(plan, ScheduleEventCount::new(events.len()))?;
        let expected = plan.id();
        let mut previous: Option<PlanPosition> = None;
        let mut positions = storage::reserve(events.len(), "keyed admission positions")?;

        for (event_index, event) in events.iter().copied().enumerate() {
            if let Some(previous) = previous
                && event.position() < previous
            {
                return Err(CompiledStreamError::EventsOutOfOrder {
                    event_index,
                    previous,
                    position: event.position(),
                });
            }
            previous = Some(event.position());

            let actual = payload_plan(event.payload());
            if actual != expected {
                return Err(CompiledStreamError::ForeignPlan {
                    event_index,
                    expected,
                    actual,
                });
            }
            let invalid = match event.payload() {
                CompiledPayload::SetParameter { slot, value } => plan
                    .parameter_targets()
                    .get(slot.index())
                    .is_some_and(|target| {
                        target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                            && value != crate::quantities::ParameterValue::ZERO
                    })
                    .then_some(slot),
                CompiledPayload::Controller(change) => {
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
            if let Some(slot) = invalid {
                return Err(CompiledStreamError::NoteContextWrite { event_index, slot });
            }
            storage::push(
                &mut positions,
                event.position(),
                "keyed admission positions",
            )?;
        }

        let (expanded, origins) = articulation::expand(plan, events)?;
        if let std::borrow::Cow::Owned(events) = expanded {
            let mut positions = storage::reserve(events.len(), "articulated admission positions")?;
            for event in &events {
                storage::push(
                    &mut positions,
                    event.position(),
                    "articulated admission positions",
                )?;
            }
            admit_linear(&positions, plan.compiled_event_share())?;
            groups::admit(plan, &events).map_err(|mut error| {
                if let CompiledStreamError::GroupIdentity { event_index, .. }
                | CompiledStreamError::GroupedLifetime { event_index, .. } = &mut error
                {
                    *event_index = origins[*event_index];
                }
                error
            })?;
            return Ok(Self {
                plan: expected,
                events,
            });
        }
        admit_linear(&positions, plan.compiled_event_share())?;
        groups::admit(plan, events)?;
        let mut retained = storage::reserve(events.len(), "keyed admitted events")?;
        for event in events {
            storage::push(&mut retained, *event, "keyed admitted events")?;
        }

        Ok(Self {
            plan: expected,
            events: retained,
        })
    }

    /// The plan this stream was admitted against.
    pub const fn plan(&self) -> PlanId {
        self.plan
    }

    /// The sounding phrase events in ascending plan order. On mono, legato and
    /// unison targets an authored key transition can emit zero, one or two edges.
    /// Placement and seek indices refer to this admitted slice.
    pub fn events(&self) -> &[PlanEvent] {
        &self.events
    }
}

impl CompiledEvent {
    /// An event at an exact engine time.
    pub const fn new(time: SampleTime, payload: CompiledPayload) -> Self {
        Self { time, payload }
    }

    /// The event's exact engine time.
    pub const fn time(self) -> SampleTime {
        self.time
    }

    /// What the event does.
    pub const fn payload(self) -> CompiledPayload {
        self.payload
    }
}

/// Why a compiled schedule could not be prepared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SchedulePrepareError {
    #[error(transparent)]
    Phrase(#[from] PhraseError),
    #[error("identity table does not carry this plan's instrument group policy")]
    GroupPlanBinding,
    /// Cold lifecycle arrays could not be reserved.
    #[error(transparent)]
    Storage(#[from] ScheduleStorageError),
    /// Cold identity-copy storage could not be reserved; no state was published.
    #[error(transparent)]
    IdentityStorage(#[from] crate::identity::IdentityStorageError),
    /// The plan's compiled producer and capacity do not match a mixed owner's
    /// compiled span.
    #[error(
        "compiled {producer} plans {planned} indices, but this span holds {actual} for {owned}"
    )]
    CompiledRangeMismatch {
        /// The producer named by the compiled plan.
        producer: crate::identity::ProducerId,
        /// The producer whose span the mixed owner pairs.
        owned: crate::identity::ProducerId,
        /// The held-note capacity declared by the plan.
        planned: crate::quantities::HeldNoteCount,
        /// The extent of the compiled span.
        actual: crate::quantities::HeldNoteCount,
    },
    /// A release names a node with no unreleased note-on before it.
    ///
    /// A compiled list is authored, so this is a malformed plan rather than a runtime
    /// condition — and it is refused here, where a caller can still be told, rather than
    /// becoming an orphan the renderer counts. Preparation is the last place the pairing is
    /// knowable: after it, the release carries only an occurrence.
    #[error("compiled event {event_index} releases a node with no note sounding")]
    UnmatchedRelease {
        /// Position in the supplied event list.
        event_index: usize,
    },

    /// The plan declares no compiled note-on producer, but the list has note edges.
    ///
    /// Identities come from an admitted producer's range, and a plan that declares none has
    /// no range to mint from. Refusing names the gap; minting from a range nobody admitted
    /// would put occurrences outside the partition every other check relies on.
    #[error("the plan declares no compiled note-on producer, but event {event_index} is a note")]
    NoCompiledNoteProducer {
        /// Position in the supplied event list.
        event_index: usize,
    },

    /// An identity could not be minted for a compiled note-on.
    #[error("compiled event {event_index} could not be given an occurrence: {source}")]
    Identity {
        /// Position in the supplied event list.
        event_index: usize,
        /// Why minting refused.
        source: crate::identity::IdentityError,
    },

    /// An event carries a slot resolved against a different plan.
    #[error(
        "compiled event {event_index} carries a slot from {actual}, but the renderer uses \
         {expected}"
    )]
    ForeignPlan {
        /// Position in the supplied event list.
        event_index: usize,
        /// The renderer's plan.
        expected: PlanId,
        /// The plan that issued the event's slot.
        actual: PlanId,
    },
    /// This stream already has a schedule, and a stream has exactly one.
    ///
    /// Two schedulers prepared from one control would each hold their own exchange and their
    /// own copy of the sequence in force, so a candidate superseding that sequence could be
    /// accepted by **both** — and since adoption is infallible, both would then adopt. The
    /// first-adopted-wins rule `SOUND-INV-018` states is a property of one exchange, and an
    /// independent review found that a second scheduler silently created a second one.
    ///
    /// A schedule is replaced by an **activation**, which is what ADR-0050 exists to
    /// provide; preparing another scheduler is not the mechanism for it.
    #[error("this stream already has a schedule; a replacement is an activation")]
    SchedulerExists,

    /// A per-note event names a node and key with no note open on it.
    #[error("compiled event {event_index} bends a node with no such note sounding")]
    UnmatchedExpression {
        /// Which event, in the caller's list.
        event_index: usize,
    },

    /// A steal's fade would end past the last representable sample (ADR-0058).
    #[error("compiled event {event_index} steals a voice whose fade ends past the clock")]
    StealUnrepresentable {
        /// Which event, in the caller's list.
        event_index: usize,
    },

    /// The steals' expansion put more into one quantum than the compiled share admits.
    #[error("the stealing expansion overruns the compiled share: {source}")]
    StealsOverrunShare {
        /// The window that overran.
        source: crate::admit::AdmissionError,
    },

    /// A candidate holds a snapshot of the minter that this stamping would strand.
    ///
    /// ADR-0050 clause 3 stamps a candidate against a copy of the authoritative table and
    /// promotes that copy at collection. A stamping committed in between advances generations
    /// the copy has never seen, and promotion would then **rewind** them — after which a
    /// later note could be given an identity that is already live. `SOUND-INV-017`'s
    /// never-reused generation is the invariant that forbids it, and refusing here is what
    /// keeps it true: the copy is what makes an abandoned candidate free, and the price is
    /// that the authoritative table stands still while one is outstanding.
    #[error("{outstanding} activation candidates are outstanding, so the minter may not move")]
    CandidateOutstanding {
        /// How many candidates have been built and neither withdrawn nor collected.
        outstanding: usize,
    },

    /// The admitted stream belongs to a different plan than the renderer.
    ///
    /// A stream-level refusal rather than a per-event one: an [`AdmittedCompiledStream`]
    /// already proved every slot belongs to *its* plan, so one comparison settles the whole
    /// list and naming an event index here would suggest the others were checked separately.
    #[error("the admitted stream belongs to {actual}, but the renderer uses {expected}")]
    ForeignStream {
        /// The renderer's plan.
        expected: PlanId,
        /// The plan the stream was admitted against.
        actual: PlanId,
    },

    /// An admitted position lies before the stream's anchor.
    ///
    /// The stream begins at the anchor, so this position is one the stream does not render.
    /// It is refused rather than skipped: ADR-0001 clause 16 forbids dropping an event
    /// silently, and a caller that meant to start here has admitted the wrong stream —
    /// a suffix is admissible whenever the whole is, so re-admitting the suffix is the
    /// answer rather than having preparation guess.
    #[error("compiled event {event_index} at {position} precedes the anchor at {anchor}")]
    BeforeAnchor {
        /// Position in the admitted event list.
        event_index: usize,
        /// The position that has no engine time in this stream.
        position: PlanPosition,
        /// The plan position the stream is anchored at.
        anchor: PlanPosition,
    },

    /// An admitted position has no representable engine time in this stream.
    ///
    /// Distinct from [`Self::BeforeAnchor`], which says the stream does not reach the
    /// position; this says the clock does. Reporting one as the other would send someone
    /// looking for a seek that never happened.
    #[error("compiled event {event_index} at {position} has no representable engine time")]
    TimeUnrepresentable {
        /// Position in the admitted event list.
        event_index: usize,
        /// The position that could not be placed.
        position: PlanPosition,
    },
}

/// Why a prepared schedule could not serve one renderer call.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum ScheduledRenderError {
    #[cfg(feature = "simulated-ingress")]
    #[error("running replacement state or ownership is inconsistent")]
    RunningReplacementState,
    /// Epoch equality does not identify one prepared plan/table instance.
    #[error("compiled schedule owns table {schedule}, but the renderer owns {renderer}")]
    TableMismatch {
        schedule: crate::identity::TableId,
        renderer: crate::identity::TableId,
    },
    #[cfg(feature = "simulated-ingress")]
    #[error("activation changed after successful exclusive session preflight: {0}")]
    SessionActivationRefused(crate::transport::ActivationRefused),
    /// The renderer was re-prepared after this schedule was stamped.
    #[error("compiled schedule belongs to {schedule}, but the renderer belongs to {renderer}")]
    EpochMismatch {
        /// Epoch captured at schedule preparation.
        schedule: StreamEpoch,
        /// Epoch of the renderer passed to the call.
        renderer: StreamEpoch,
    },
    /// The caller advanced the renderer without releasing the schedule's next event.
    #[error("compiled event at {event} is behind the renderer clock at {clock}")]
    MissedEvent {
        /// The first event the scheduler has not presented.
        event: SampleTime,
        /// First frame of the next unrendered quantum.
        clock: SampleTime,
    },
    /// The call's quantum-index window cannot be represented.
    #[error("the scheduled render window beginning at {clock} is not representable")]
    CallSpanUnrepresentable {
        /// First frame of the attempted window.
        clock: SampleTime,
    },
    /// The prepared list violated its summed per-quantum bound.
    ///
    /// Preparation makes this unreachable for a valid scheduler. The audio-thread scan
    /// retains the check so its work remains bounded even if that invariant regresses.
    #[error(
        "the compiled window at {clock} presents at least {presented_at_least} events, above \
         the {admissible} this call can admit"
    )]
    EventWindowTooDense {
        /// First frame of the attempted window.
        clock: SampleTime,
        /// Lower bound on how many events occupy the window.
        presented_at_least: usize,
        /// Sum of the per-quantum bounds over the quanta the call renders.
        admissible: usize,
    },
    /// An activation's displacement moved an event past the end of engine time.
    ///
    /// ADR-0050 clause 1 displaces every placed event by `effective - requested`, and a
    /// far-future event under a large shift can leave the representable range. It is an
    /// error rather than the end of the list: a scan that stopped here would silently drop
    /// that event and every one after it while the cursor never reached completion, which
    /// ADR-0001 clause 16 forbids and which no counter would show.
    #[error("an event at {time} displaced by {shift} has no representable engine time")]
    EventTimeUnrepresentable {
        /// The event's stamped time, before displacement.
        time: SampleTime,
        /// The activation shift in force.
        shift: crate::time::FrameCount,
    },

    /// The renderer rejected the selected span or output block.
    #[error("scheduled rendering failed: {0}")]
    Render(#[from] crate::diagnostics::RenderError),

    /// A second arbiter was offered to a schedule already publishing through one.
    ///
    /// ADR-0046 clause 2 admits exactly one arbiter per stream. A fresh store each callback
    /// would satisfy every capacity bound while silently restarting the stream's high-water
    /// history, which is the measurement Phase 3 exists to take, so the substitution is
    /// refused rather than tolerated.
    #[error("this schedule publishes through {latched}, but {offered} was supplied")]
    ForeignArbiter {
        /// The arbiter this schedule adopted.
        latched: crate::publish::ArbiterId,
        /// The one the call supplied.
        offered: crate::publish::ArbiterId,
    },

    /// An ingress store this stream never adopted was supplied to the drain.
    ///
    /// The off-thread half marks a store when it adopts it, and this reads that mark rather
    /// than keeping a second latch: two latches can disagree, and a caller offering into
    /// store A while rendering store B wedged the stream permanently.
    ///
    /// **Refusing strands nothing**, because every offer goes through the control that sets
    /// the mark, so an unadopted store is empty. What it prevents is that empty store's zero
    /// counters overwriting the adopted one's totals in the report, since the drain mirrors
    /// them rather than accumulating.
    #[error("ingress store {store} was not adopted by stream {stream}")]
    UnadoptedIngressStore {
        /// The store that was supplied.
        store: crate::ingress::IngressStoreId,
        /// The stream that was asked to drain it.
        stream: crate::time::StreamEpoch,
    },
    /// Publication could not seal this call's input.
    ///
    /// **The stream is over when this is returned.** ADR-0046 clause 7 makes a share
    /// overrun or an over-full batch a contract violation rather than a load condition, so
    /// the renderer has already taken its terminal response — silence over this callback
    /// and every later one in the epoch, both carries invalidated, `needs_reprepare`
    /// published — before the error reaches the caller. Nothing here is retryable.
    #[error("publication failed and the stream was faulted: {0}")]
    Publication(#[from] crate::publish::PublicationFault),
}

/// A prepared, epoch-stamped compiled list and its release cursor.
#[derive(Debug)]
#[must_use]
pub struct CompiledEventScheduler {
    epoch: StreamEpoch,
    table: crate::identity::TableId,
    arbiter: Option<crate::publish::ArbiterId>,
    max_events_per_quantum: EventCount,
    events: Vec<TimedEvent>,
    next: usize,
    /// The activation sequence in force for this stream.
    ///
    /// Changes at adoption alone (clause 6), which is what lets an abandoned candidate
    /// consume nothing and what orders two candidates built against one value.
    in_force: crate::transport::ActivationSequence,
    /// ADR-0050's single-slot exchange, in both directions.
    exchange: crate::transport::Exchange,
    /// Whether an adopted activation still owes the session share its mass-release charge.
    ///
    /// ADR-0050 clause 5's release runs inside adoption, between renderer calls, where no
    /// publication window is open. The charge therefore waits for the first call that
    /// renders a quantum — which is not always the next call, because one served entirely
    /// from the carry opens a window with no rows at all.
    owed_release_charge: bool,
    /// Already admitted scalar session operations at the next rendered boundary.
    session_operations: EventCount,
    /// ADR-0051 clause 1's catch-up batch, swapped in at adoption and spent once.
    ///
    /// The buffer is kept after it is spent so adoption can swap into it again without
    /// allocating on the audio thread; `catch_up_len` is what says how much of it is live.
    catch_up: Vec<crate::render::TimedEvent>,
    catch_up_len: usize,
    /// ADR-0058 clause 5: releases preparation dropped because a steal had ended their note.
    released_after_steal: usize,
    /// And bends dropped for the same reason.
    expressions_after_steal: usize,
    /// How far the placed schedule is displaced from where it was stamped.
    ///
    /// ADR-0050 clause 1. A candidate is stamped against the time it **requested**, and
    /// adoption may snap that forward to a quantum boundary; every placed event is then
    /// displaced by the same `effective - requested`. The displacement is uniform, so an
    /// `O(1)` value reproduces it and no per-event pass runs on the audio thread — which is
    /// the whole reason it is stored rather than applied by rewriting the list.
    ///
    /// This is a **placement**, not a clamp: an event's engine time is a function of its plan
    /// position and the anchor, and the anchor moved. The published stamp is the time the
    /// event genuinely happens.
    ///
    /// A [`FrameCount`](crate::time::FrameCount) rather than a `u64`: it is a distance in
    /// frames that persists in the stream's state and is added to a [`SampleTime`], so the
    /// unit belongs in the type rather than in the name.
    shift: crate::time::FrameCount,
}

impl CompiledEventScheduler {
    /// How many compiled releases named a note a steal had already ended (ADR-0058).
    pub const fn released_after_steal(&self) -> usize {
        self.released_after_steal
    }

    /// How many compiled bends named a note a steal had already ended.
    pub const fn expressions_after_steal(&self) -> usize {
        self.expressions_after_steal
    }

    /// Place an admitted stream at the transport's anchor and stamp it.
    ///
    /// **Capacity is not decided here.** [`AdmittedCompiledStream`] already proved the
    /// stream fits its share at every anchor phase, so preparation only has to place it:
    /// re-deciding would mean two proofs of one property, and the one that is wrong is
    /// whichever the caller did not read.
    ///
    /// Placement is the anchor's forward mapping and nothing else, which keeps ADR-0032
    /// clause 27's "anchoring is the only place the two vocabularies meet" true of this
    /// path. Adding a constant preserves order, so the placed list is ascending because the
    /// admitted one was — there is no second ordering check and no second ordering policy.
    ///
    /// **The anchor comes from the control**, which ADR-0050 clause 9 makes its owner. An
    /// earlier revision took it as an argument so that a caller could state a post-seek
    /// pairing the renderer did not yet hold; with an owner there is nothing for a caller to
    /// state, and the class of error that argument existed to catch cannot arise.
    ///
    /// **The renderer is not a parameter, and that is the point of clause 9.** An earlier
    /// revision took `&PreparedRenderer` to read the plan and the epoch from it; an
    /// independent review established that this splits the ownership in name only, because
    /// an off-thread builder cannot hold a shared borrow of a value the audio thread
    /// mutates. The control carries the plan and the epoch, so nothing here touches the
    /// audio-thread half.
    ///
    /// A schedule prepared against one stream and rendered by another is refused where it
    /// becomes wrong rather than here: the stamped events carry this control's epoch, and
    /// `render` refuses a renderer whose epoch or prepared table differs. Checking at preparation would
    /// need the renderer back, which is what this signature exists to avoid.
    pub fn prepare(
        control: &mut StreamControl,
        stream: &AdmittedCompiledStream,
    ) -> Result<Self, SchedulePrepareError> {
        let expected = control.plan_id();
        if stream.plan() != expected {
            return Err(SchedulePrepareError::ForeignStream {
                expected,
                actual: stream.plan(),
            });
        }

        // The **transport's** pairing, from the half that owns it. ADR-0050 clause 9 puts the
        // anchor on the control side, so this is read rather than supplied — a caller cannot
        // state a pairing it does not hold, which removes the whole class of error the
        // explicit argument existed to catch.
        let placed = place_admitted(stream, control.anchor())?;

        Self::from_stamping(control, |control| stamp_compiled_counted(control, &placed))
    }

    /// The one schedule this stream has, from a stamping performed against its control.
    ///
    /// Shared by the keyed and the exact preparation so both families reach the same
    /// one-schedule rule, the same release cursor and the same hot render path; only how a
    /// placed list is paired differs, and that is decided inside the stamping.
    fn from_stamping(
        control: &mut StreamControl,
        stamp: impl FnOnce(&mut StreamControl) -> Result<StampedCounts, SchedulePrepareError>,
    ) -> Result<Self, SchedulePrepareError> {
        let epoch = control.epoch();
        // The **compiled share**, not the per-quantum cap: ADR-0046 clause 1 partitions the
        // cap across six producers, and this producer spends its own. Carried so the audio
        // thread can bound one call's window without reaching for the profile.
        let max_events_per_quantum = control.plan().compiled_event_share();

        // One schedule per stream, and it is the exchange that makes this a rule rather than
        // a preference: two schedulers are two exchanges, and one candidate accepted by each
        // would be adopted twice.
        if control.has_scheduler() {
            return Err(SchedulePrepareError::SchedulerExists);
        }

        let (stamped, released_after_steal, expressions_after_steal) = stamp(control)?;
        control.scheduler_prepared();
        Ok(Self {
            epoch,
            table: control.table_id(),
            arbiter: None,
            max_events_per_quantum,
            released_after_steal,
            expressions_after_steal,
            events: stamped,
            next: 0,
            // The stream's first and only schedule, so the transport state it starts from is
            // the stream's own beginning. An earlier revision inherited these from the
            // control to make a *second* scheduler behave; the rule above is what replaced
            // that, because two schedulers were never one stream.
            in_force: crate::transport::ActivationSequence::INITIAL,
            exchange: crate::transport::Exchange::Empty,
            owed_release_charge: false,
            session_operations: EventCount::measured(0),
            catch_up: Vec::new(),
            catch_up_len: 0,
            shift: crate::time::FrameCount::ZERO,
        })
    }

    /// Whether every compiled event has been presented successfully.
    pub const fn is_complete(&self) -> bool {
        self.next == self.events.len()
    }

    /// The activation sequence this stream is running under.
    pub const fn in_force(&self) -> crate::transport::ActivationSequence {
        self.in_force
    }

    /// Take the retired activation, if adoption has produced one.
    ///
    /// The off-thread half calls this. Until it does, the slot is occupied and a further
    /// offer is refused — which is `HOST-INV-022`'s backpressure and the signal that this
    /// half has fallen behind. Collecting is also what tells the control that adoption
    /// happened, and therefore when to promote the working copy it has been holding.
    pub fn collect(&mut self) -> Option<Box<crate::transport::TransportActivation>> {
        self.take_retired()
    }

    /// The exclusive host has closed this stream and fenced callback access. Return
    /// even an unadopted candidate for off-thread withdrawal during final teardown.
    /// This does not cancel an activation in a stream that can continue rendering.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn close_exchange(&mut self) -> Option<Box<crate::transport::TransportActivation>> {
        match std::mem::take(&mut self.exchange) {
            crate::transport::Exchange::Pending(value)
            | crate::transport::Exchange::Retired(value) => Some(value),
            crate::transport::Exchange::Empty => None,
        }
    }

    /// Cold inspection of the `ProducerClass::Session` units owed on the first quantum
    /// of a fresh running-reset successor (`owed_release_charge + catch_up_len`).
    #[cfg(feature = "simulated-ingress")]
    pub(crate) const fn initial_session_cost(&self) -> usize {
        self.catch_up_len
            .saturating_add(self.owed_release_charge as usize)
    }

    /// Cold read-only check whether `override_initial_catch_up` can update `slot`
    /// in place without being overwritten by a compiled write at `<= boundary`.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn can_override_initial_catch_up(
        &self,
        slot: crate::plan::ParameterSlot,
        boundary: SampleTime,
    ) -> bool {
        let shift = self.shift.as_u64();
        let boundary_raw = boundary.as_u64();
        for event in self.events.get(self.next..).unwrap_or(&[]) {
            let Some(placed_time) = event.envelope().time().as_u64().checked_add(shift) else {
                return false;
            };
            if placed_time > boundary_raw {
                break;
            }
            if matches!(
                event.payload(),
                crate::render::EventPayload::SetParameter { slot: target, .. } if target == slot
            ) {
                return false;
            }
        }
        let len = self.catch_up_len.min(self.catch_up.len());
        self.catch_up[..len].iter().any(|event| {
            matches!(
                event.payload(),
                crate::render::EventPayload::SetParameter { slot: target, .. } if target == slot
            )
        })
    }

    /// Cold in-place override of a `SetParameter` entry already queued in `catch_up`
    /// for a fresh unrendered successor. Refuses (`false`) when the compiled timeline
    /// itself writes `slot` at `boundary`, since catch-up runs before compiled events
    /// and would otherwise be overwritten during the fade. Intra-quantum writes after
    /// `boundary` take effect at the following boundary for quantum-rate slots.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn override_initial_catch_up(
        &mut self,
        slot: crate::plan::ParameterSlot,
        value: crate::quantities::ParameterValue,
        boundary: SampleTime,
    ) -> bool {
        if !self.can_override_initial_catch_up(slot, boundary) {
            return false;
        }
        let mut updated = false;
        let len = self.catch_up_len.min(self.catch_up.len());
        for event in &mut self.catch_up[..len] {
            if let crate::render::EventPayload::SetParameter { slot: target, .. } = event.payload()
                && target == slot
            {
                *event = crate::render::TimedEvent::new(
                    event.envelope(),
                    crate::render::EventPayload::SetParameter { slot, value },
                );
                updated = true;
            }
        }
        updated
    }
}

/// Place only an already admitted stream at its owner's anchor, off the audio thread.
pub(crate) fn place_admitted(
    stream: &AdmittedCompiledStream,
    anchor: StreamAnchor,
) -> Result<Vec<CompiledEvent>, SchedulePrepareError> {
    let mut placed = Vec::with_capacity(stream.events().len());
    for (event_index, event) in stream.events().iter().copied().enumerate() {
        let time = locate_admitted(anchor, event_index, event.position())?;
        placed.push(CompiledEvent::new(time, event.payload()));
    }
    Ok(placed)
}

/// One admitted position's engine time at `anchor`, or why it has none. Shared by the keyed
/// and the exact placement so both refuse a position before the anchor by one rule.
fn locate_admitted(
    anchor: StreamAnchor,
    event_index: usize,
    position: PlanPosition,
) -> Result<SampleTime, SchedulePrepareError> {
    match anchor.locate(position) {
        Located::At(time) => Ok(time),
        Located::BeforeAnchor => Err(SchedulePrepareError::BeforeAnchor {
            event_index,
            position,
            anchor: anchor.position(),
        }),
        Located::Unrepresentable => Err(SchedulePrepareError::TimeUnrepresentable {
            event_index,
            position,
        }),
    }
}

const fn payload_plan(payload: CompiledPayload) -> PlanId {
    match payload {
        CompiledPayload::Controller(change) => change.slot().parameter().plan(),
        CompiledPayload::SetParameter { slot, .. } => slot.plan(),
        CompiledPayload::NoteOn { slot, .. }
        | CompiledPayload::NoteOff { slot, .. }
        | CompiledPayload::Expression { slot, .. }
        | CompiledPayload::Bend { slot, .. } => slot.plan(),
    }
}

mod hot;

pub mod exact;

/// Stamp a compiled list with this stream's epoch, minting an occurrence for every note-on.
///
/// **The sanctioned way to obtain note identities.** A producer cannot mint them itself: the
/// ranges are the plan's, partitioned at admission, and reaching around this would put
/// occurrences outside the partition every other check relies on.
///
/// Shared by the compiled scheduler and the offline renderer rather than written twice: two
/// implementations of "which note-on does this release end" is how they come to disagree.
///
/// The epoch is the **stream's own**, read from the control rather than taken as an
/// argument. Taking one from the caller would let a list be stamped with another stream's
/// epoch: it would succeed, reserve occurrences here, and then be discarded event by event
/// as stale — reserving a producer's whole range against a render that never happens. The
/// plan comes from the same place, so there is nothing for a caller to pair wrongly: the
/// control holds both, and ADR-0050 clause 9 is why it holds the plan at all.
///
/// The occurrences the list leaves **outstanding** — the note-ons it never paired — are
/// recorded on the control rather than returned. Those are what the schedule still reserves,
/// and ADR-0050 clause 3 is what consumes them, from a value the audio thread does not own.
///
/// **All or nothing.** A refused list leaves the minter exactly as it found it. Pairing,
/// provenance and producer presence are all decided before the first mint — but minting can
/// fail on its own, because a list can pair correctly and still hold more notes at once than
/// the producer's range admits, and a check for that before the first mint would have to
/// reimplement allocation. So the minting pass works on a copy and assigns it back only on
/// success. Anything less leaves occurrences reserved for a list that was never returned,
/// and the next attempt fails as false over-emission.
pub fn stamp_compiled(
    control: &mut StreamControl,
    events: &[CompiledEvent],
) -> Result<Vec<TimedEvent>, SchedulePrepareError> {
    stamp_against_control(control, |minter, plan, epoch| {
        let (events, origins) = articulation::expand(plan, events)?;
        stamp_all(minter, plan, epoch, &events)
            .map_err(|error| crate::stream::rebase(error, &origins))
    })
    .map(|(stamped, _, _)| stamped)
}

/// [`stamp_compiled`], with the count of releases dropped after a steal (ADR-0058).
pub(crate) fn stamp_compiled_counted(
    control: &mut StreamControl,
    events: &[CompiledEvent],
) -> Result<StampedCounts, SchedulePrepareError> {
    stamp_against_control(control, |minter, plan, epoch| {
        stamp_all(minter, plan, epoch, events)
    })
}

/// The stamped events, and the releases and the per-note events dropped after a steal.
pub(crate) type StampedCounts = (Vec<TimedEvent>, usize, usize);

/// Run one stamping against the control's own table, committing it only on success.
///
/// The keyed and the exact family both stamp through here, so the candidate refusal, the
/// commit-or-discard copy and the outstanding record are one rule rather than two.
fn stamp_against_control(
    control: &mut StreamControl,
    stamp: impl FnOnce(
        &mut crate::identity::IdentityTable,
        &CompiledPlan,
        StreamEpoch,
    ) -> Result<Stamped, SchedulePrepareError>,
) -> Result<StampedCounts, SchedulePrepareError> {
    // Refused before anything is read: a candidate outstanding means a snapshot of this
    // minter exists that promotion will install, and any generation this stamping advanced
    // would be rewound by it.
    let outstanding = control.outstanding_candidates();
    if outstanding > 0 {
        return Err(SchedulePrepareError::CandidateOutstanding { outstanding });
    }

    let epoch = control.epoch();
    // Commit-or-discard against the control's own table, which is what [`stamp_into`] does
    // not decide: it works on whatever minter it is handed, and this is the caller that
    // hands it the authoritative one.
    let plan = std::sync::Arc::clone(control.plan_arc());
    let mut minter = control.minter_mut().working_copy()?;
    let stamped = stamp(&mut minter, &plan, epoch)?;
    // Allocate the accumulated reservation set before committing either owner.
    let outstanding = control.prepare_outstanding(&stamped.outstanding)?;
    *control.minter_mut() = minter;
    // What this list left live, recorded where a replacement can reach it without borrowing
    // the audio thread's schedule.
    control.install_outstanding(outstanding);
    Ok((
        stamped.events,
        stamped.released_after_steal,
        stamped.expressions_after_steal,
    ))
}

/// One producer's open notes, in the order they were opened, with ADR-0058's rule for a
/// full producer and `SOUND-INV-025`'s rule for a release.
///
/// **The one pairing authority.** Four walks decide which note-on a release ends and what a
/// note-on does when every admitted index is held — stamping's two passes, an activation's
/// history and suffix, and a loop's repeating pass — and four hand-rolled copies of that rule
/// are how they came to disagree (a depth kept per node where the rule was per node and
/// key). Each walk now holds one or two of these, tagged with what it needs to know about an
/// entry, and asks.
///
/// Off the audio thread: it allocates as it grows, bounded by the producer's admitted range.
///
/// **The address is in the predicate, not the tag.** An entry keeps the [`NoteAddress`] its
/// note-on carried, and every pairing question — which entry a release ends, which one a
/// per-note event addresses, whether a stolen note awaits its release — is asked with an
/// address. A keyed address carries no reference, so the predicate is the slot and key and
/// pairing stays newest first, exactly as it was. An exact address carries the reference, so
/// the same predicate names one note whatever its key shares with others. Victim selection is
/// the policy's and never reads a reference. One admitted stream has one family, so a keyed
/// question never meets an exact entry.
#[derive(Debug, Clone)]
pub(crate) struct OpenNotes<T> {
    entries: Vec<OpenNote<T>>,
    /// Notes taken by a steal whose own release is still to come, with the tag they had.
    stolen: Vec<OpenNote<T>>,
    capacity: u32,
    policy: crate::ir::StealingPolicy,
}

/// One open note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpenNote<T> {
    pub(crate) slot: crate::plan::NoteSlot,
    pub(crate) key: crate::quantities::MidiNote,
    /// The exact reference its note-on carried; `None` in a keyed stream.
    pub(crate) reference: Option<exact::ExactNoteReference>,
    pub(crate) tag: T,
    /// How far the note's edges are displaced: the fade it waited for, where it took a voice
    /// by ADR-0058's fade-then-start, and zero otherwise. Its release is displaced by the
    /// same amount, so a note keeps its authored length and its release never precedes
    /// its start — an independent read found the release left at its authored position,
    /// which ended a note shorter than the fade before it began and left it sounding.
    pub(crate) delay: crate::time::FrameCount,
    /// When the note-on was placed, in frames.
    pub(crate) opened: u64,
    /// When the note starts sounding: `opened` plus `delay`.
    pub(crate) starts: u64,
    /// When its displaced release lands, once released; the voice is committed until then,
    /// and the book keeps the entry, ineligible for a steal, until then.
    pub(crate) ends: Option<u64>,
}

impl<T> OpenNote<T> {
    /// Whether this entry is the note `address` names: the slot and key, and the reference
    /// where the address carries one.
    fn is_addressed_by(&self, address: NoteAddress) -> bool {
        self.slot == address.slot && self.key == address.key && self.reference == address.reference
    }
}

/// Which note a placed note edge names, as the pairing authority reads it.
///
/// A keyed edge names a slot and key and pairs newest first; an exact edge also carries the
/// reference its note-on was given and pairs with that note alone. The slot stays on every
/// exact edge: it is what the plan check reads, and an exact edge whose slot or key differs
/// from its note-on's is a malformed stream that admission refuses by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoteAddress {
    pub(crate) slot: crate::plan::NoteSlot,
    pub(crate) key: crate::quantities::MidiNote,
    pub(crate) reference: Option<exact::ExactNoteReference>,
}

impl NoteAddress {
    /// The address a keyed edge carries.
    pub(crate) const fn keyed(
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Self {
        Self {
            slot,
            key,
            reference: None,
        }
    }
}

/// How a steal is performed, from the policy and the taken note (ADR-0058 clause 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StealShape {
    /// `SameNote` on a held note of the same node and key: the held note ends and the new
    /// one starts at the new note's position, with no fade and no reset.
    Retrigger,
    /// The taken voice fades over these frames, is reset, and the new note starts there.
    FadeThenStart(crate::time::FrameCount),
}

/// What a note-on did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opened<T> {
    /// A free index was taken.
    Admitted,
    /// Every index was held and the policy steals: this note was ended for the new one.
    Stole(OpenNote<T>),
    /// Every index was held and the policy refuses.
    Refused,
}

/// What a release resolved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closed<T> {
    /// The newest open note on the slot with the key, ended.
    Paired(OpenNote<T>),
    /// The note was taken by a steal before its release arrived: nothing to end, and the
    /// release is counted as `released_after_steal` rather than as an orphan.
    DroppedAfterSteal(T),
    /// No open or stolen note on the slot has the key.
    Unmatched,
}

impl<T: Copy> OpenNotes<T> {
    #[cfg(test)]
    pub(crate) fn new(capacity: u32, policy: crate::ir::StealingPolicy) -> Self {
        Self {
            entries: Vec::new(),
            stolen: Vec::new(),
            capacity,
            policy,
        }
    }

    /// Forget every note whose displaced release has passed: its voice is free again.
    fn purge(&mut self, now: u64) {
        self.entries
            .retain(|open| open.ends.is_none_or(|ends| ends > now));
    }

    /// Whether a held note's voice may be taken at `now`: it has started, and it is not in
    /// the tail before a displaced release. A voice committed to a note that has not yet
    /// started, or to one ending shortly, is not taken — taking it would put two notes on
    /// one instance, the deferred start of one clobbering the other. An independent read
    /// found both cases open.
    fn eligible(open: &OpenNote<T>, now: u64) -> bool {
        open.starts <= now && open.ends.is_none()
    }

    /// Open the note `address` names at `now`, stealing under the policy if every index is
    /// held. The victim is the policy's: a reference never decides which voice is taken.
    #[cfg(test)]
    pub(crate) fn open_at(&mut self, now: u64, address: NoteAddress, tag: T) -> Opened<T> {
        match self.open_at_with::<storage::Grow>(now, address, tag) {
            Ok(opened) => opened,
            Err(never) => match never {},
        }
    }

    pub(crate) fn open_at_with<P: storage::BookStorage>(
        &mut self,
        now: u64,
        address: NoteAddress,
        tag: T,
    ) -> Result<Opened<T>, P::Error> {
        self.open_for_plan_with::<P>(now, address, tag, None)
    }

    pub(crate) fn open_for_plan_with<P: storage::BookStorage>(
        &mut self,
        now: u64,
        address: NoteAddress,
        tag: T,
        plan: Option<&CompiledPlan>,
    ) -> Result<Opened<T>, P::Error> {
        self.purge(now);
        let NoteAddress {
            slot,
            key,
            reference,
        } = address;
        let entry = OpenNote {
            slot,
            key,
            reference,
            tag,
            delay: crate::time::FrameCount::ZERO,
            opened: now,
            starts: now,
            ends: None,
        };
        let grouped = plan.filter(|plan| plan.has_voice_group_policy());
        let group = grouped.and_then(|plan| plan.note_voice_group(slot));
        let in_grant = |open: &OpenNote<T>| {
            grouped.is_none_or(|plan| plan.note_voice_group(open.slot) == group)
        };
        let (full, policy) = if let Some(plan) = grouped {
            let Some(grant) = plan.voice_group_grants().iter().find(|grant| {
                Some(grant.instrument()) == group
                    && Some(grant.producer()) == plan.compiled_note_producer()
            }) else {
                return Ok(Opened::Refused);
            };
            (
                self.entries.iter().filter(|open| in_grant(open)).count() as u64
                    >= u64::from(grant.notes().get()),
                grant.stealing(),
            )
        } else {
            (
                self.entries.len() as u64 >= u64::from(self.capacity),
                self.policy,
            )
        };
        if !full {
            P::insert(&mut self.entries, entry)?;
            return Ok(Opened::Admitted);
        }
        let eligible = |open: &OpenNote<T>| in_grant(open) && Self::eligible(open, now);
        let oldest = self.entries.iter().position(eligible);
        let victim = match policy {
            crate::ir::StealingPolicy::None => return Ok(Opened::Refused),
            crate::ir::StealingPolicy::Oldest { .. } => oldest,
            crate::ir::StealingPolicy::SameNote { .. } => self
                .entries
                .iter()
                .rposition(|open| open.slot == slot && open.key == key && eligible(open))
                .or(oldest),
        };
        let Some(victim) = victim else {
            // Nothing may be taken: every voice is waiting to start or to end. Refused, as
            // an over-emission is.
            return Ok(Opened::Refused);
        };
        let taken = self.entries.remove(victim);
        P::insert(&mut self.stolen, taken)?;
        P::insert(&mut self.entries, entry)?;
        let shape = Self::steal_shape(policy, &taken, slot, key);
        if plan.is_some()
            && let StealShape::FadeThenStart(fade) = shape
        {
            self.delay_newest(fade);
        }
        Ok(Opened::Stole(taken))
    }

    /// Release the newest open note on the slot with the key, at `now`.
    ///
    /// The entry stays until its displaced release has passed, still holding its voice, so a
    /// note-on in between finds the voice committed rather than free.
    pub(crate) fn close(
        &mut self,
        now: u64,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Closed<T> {
        self.close_at(now, NoteAddress::keyed(slot, key))
    }

    /// Release the newest open note `address` names, at `now` — for an exact address, the
    /// one note its reference opened, or that note's steal record.
    pub(crate) fn close_at(&mut self, now: u64, address: NoteAddress) -> Closed<T> {
        self.purge(now);
        if let Some(position) = self
            .entries
            .iter()
            .rposition(|open| open.is_addressed_by(address) && open.ends.is_none())
            && let Some(open) = self.entries.get_mut(position)
        {
            open.ends = Some(now.saturating_add(open.delay.as_u64()));
            return Closed::Paired(*open);
        }
        if let Some(position) = self
            .stolen
            .iter()
            .position(|open| open.is_addressed_by(address))
        {
            return Closed::DroppedAfterSteal(self.stolen.remove(position).tag);
        }
        Closed::Unmatched
    }

    /// The newest unreleased note on the slot with the key that a per-note event may address
    /// at `now`. Released notes kept in their fade tail still reserve their voice, but are
    /// no longer open to per-note bends or expressions (`SOUND-INV-021`).
    pub(crate) fn find(
        &mut self,
        now: u64,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Option<OpenNote<T>> {
        self.find_at(now, NoteAddress::keyed(slot, key))
    }

    /// The newest unreleased note `address` names that a per-note event may address at `now`.
    /// Entries awaiting a displaced release still hold their voice, but cannot accept later
    /// per-note updates (displacing them by the fade would place them after the release).
    pub(crate) fn find_at(&mut self, now: u64, address: NoteAddress) -> Option<OpenNote<T>> {
        self.purge(now);
        self.entries
            .iter()
            .rev()
            .find(|open| open.is_addressed_by(address) && open.ends.is_none())
            .copied()
    }

    /// Whether a note on the slot with the key was taken by a steal and awaits its release.
    pub(crate) fn taken(
        &self,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> bool {
        self.taken_at(NoteAddress::keyed(slot, key))
    }

    /// Whether the note `address` names was taken by a steal and awaits its release.
    pub(crate) fn taken_at(&self, address: NoteAddress) -> bool {
        self.stolen.iter().any(|open| open.is_addressed_by(address))
    }

    /// The notes open and unreleased, oldest first.
    #[cfg(test)]
    pub(crate) fn entries(&self) -> Vec<OpenNote<T>> {
        self.entries
            .iter()
            .copied()
            .filter(|open| open.ends.is_none())
            .collect()
    }

    /// Borrow unreleased entries in the same oldest-first order as entries(),
    /// without allocating a snapshot.
    pub(crate) fn unreleased(&self) -> impl Iterator<Item = &OpenNote<T>> {
        self.entries.iter().filter(|open| open.ends.is_none())
    }

    /// Copy the complete scratch allocation cold, preserving its capacity and policy.
    pub(crate) fn try_copy(&self) -> Result<Self, ScheduleStorageError> {
        let mut entries = storage::reserve(self.entries.capacity(), "copied note book")?;
        for entry in &self.entries {
            storage::push(&mut entries, *entry, "copied note book")?;
        }
        let mut stolen = storage::reserve(self.stolen.capacity(), "copied stolen book")?;
        for entry in &self.stolen {
            storage::push(&mut stolen, *entry, "copied stolen book")?;
        }
        Ok(Self {
            entries,
            stolen,
            capacity: self.capacity,
            policy: self.policy,
        })
    }
    pub(crate) fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, ScheduleStorageError> {
        storage::add(
            storage::bytes::<OpenNote<T>>(self.entries.capacity())?,
            storage::bytes::<OpenNote<T>>(self.stolen.capacity())?,
        )
    }

    /// Record a refused note without erasing its exact occurrence address.
    #[cfg(test)]
    pub(crate) fn record_at(&mut self, now: u64, address: NoteAddress, tag: T) {
        match self.record_at_with::<storage::Grow>(now, address, tag) {
            Ok(()) => (),
            Err(never) => match never {},
        }
    }

    pub(crate) fn record_at_with<P: storage::BookStorage>(
        &mut self,
        now: u64,
        address: NoteAddress,
        tag: T,
    ) -> Result<(), P::Error> {
        let NoteAddress {
            slot,
            key,
            reference,
        } = address;
        P::insert(
            &mut self.entries,
            OpenNote {
                slot,
                key,
                reference,
                tag,
                delay: crate::time::FrameCount::ZERO,
                opened: now,
                starts: now,
                ends: None,
            },
        )
    }

    /// How the steal that took `victim` for a note on `slot` and `key` is performed.
    ///
    /// Only `SameNote` retriggers, and only a taken note on the same node and key: under
    /// `Oldest` a taken note that happens to share the key still fades, because the policy
    /// names the oldest voice and says nothing about keys.
    pub(crate) fn steal_shape(
        policy: crate::ir::StealingPolicy,
        victim: &OpenNote<T>,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> StealShape {
        match policy {
            crate::ir::StealingPolicy::SameNote { fade } => {
                if victim.slot == slot && victim.key == key {
                    StealShape::Retrigger
                } else {
                    StealShape::FadeThenStart(fade)
                }
            }
            crate::ir::StealingPolicy::Oldest { fade } => StealShape::FadeThenStart(fade),
            crate::ir::StealingPolicy::None => {
                StealShape::FadeThenStart(crate::time::FrameCount::ZERO)
            }
        }
    }

    /// Record how far the newest entry's edges are displaced: it starts that much later.
    pub(crate) fn delay_newest(&mut self, delay: crate::time::FrameCount) {
        if let Some(newest) = self.entries.last_mut() {
            newest.delay = delay;
            newest.starts = newest.opened.saturating_add(delay.as_u64());
        }
    }

    /// Give the newest entry its tag, once the minter has issued it.
    pub(crate) fn retag_newest(&mut self, tag: T) {
        if let Some(newest) = self.entries.last_mut() {
            newest.tag = tag;
        }
    }
}

/// What stamping produced.
pub(crate) struct Stamped {
    /// The stamped events, ascending by time.
    pub(crate) events: Vec<TimedEvent>,
    /// The identities the list opened and never released.
    pub(crate) outstanding: Vec<crate::identity::NoteIdentity>,
    /// Releases dropped because a steal had already ended their note (ADR-0058 clause 5).
    pub(crate) released_after_steal: usize,
    /// Bends dropped for the same reason: expression addressed to a taken note.
    pub(crate) expressions_after_steal: usize,
}

/// Cold backing required by [`stamp_into`], excluding its borrowed inputs and
/// original minter. Grouped stamping includes a complete candidate identity view,
/// charged in full even when immutable policy backing is physically shared.
pub fn stamp_into_storage_bound(
    minter: &crate::identity::IdentityTable,
    plan: &CompiledPlan,
    events: ScheduleEventCount,
) -> Result<crate::quantities::PreparedBytes, SchedulePrepareError> {
    if !minter.matches_group_policy(plan) {
        return Err(SchedulePrepareError::GroupPlanBinding);
    }
    let schedule = if articulation::required(plan) {
        let expanded = events
            .get()
            .checked_mul(2)
            .ok_or(ScheduleStorageError::Layout)?;
        let scratch = storage::add(
            storage::bytes::<articulation::Press>(events.get())?,
            storage::bytes::<Option<usize>>(events.get())?,
        )?;
        let stamps = ScheduleStorageQuote::for_plan(plan, ScheduleEventCount::new(expanded))?
            .construction_backing_bound();
        storage::add(
            storage::add(
                storage::bytes::<CompiledEvent>(expanded)?,
                storage::bytes::<usize>(expanded)?,
            )?,
            stamps.max(scratch),
        )?
    } else {
        ScheduleStorageQuote::for_plan(plan, events)?.construction_backing_bound()
    };
    if plan.has_voice_group_policy() {
        let candidate = minter.working_copy_backing_bound()?;
        Ok(storage::add(schedule, candidate)?)
    } else {
        Ok(schedule)
    }
}

/// Give every compiled note an occurrence, pairing releases and stealing under ADR-0058.
///
/// Pass one refuses everything that can be refused — a foreign node, a note with no producer,
/// a release with nothing to pair — before anything is minted. Pass two mints, and where a
/// note-on finds every admitted index held it takes one under the plan's policy: the taken
/// note is ended in the minter, its voice fades from the new note's position, and the new
/// note starts on that voice when the fade completes. A `SameNote` retrigger on a held key
/// ends the held note and starts the new one at the same position with no fade. The taken
/// note's own later release is dropped and counted. Both passes hold the same `OpenNotes`
/// rule. Pass two additionally checks the actual minter's existing holds and
/// remaining generations. Grouped stamping commits its working copy only on success;
/// [`stamp_into_storage_bound`] includes that candidate's full fee.
pub fn stamp_into(
    minter: &mut crate::identity::IdentityTable,
    plan: &CompiledPlan,
    epoch: StreamEpoch,
    events: &[CompiledEvent],
) -> Result<(Vec<TimedEvent>, Vec<crate::identity::NoteIdentity>), SchedulePrepareError> {
    let _quote = stamp_into_storage_bound(minter, plan, ScheduleEventCount::new(events.len()))?;
    let (expanded, origins) = articulation::expand(plan, events)?;
    let events = expanded.as_ref();
    if plan.has_voice_group_policy() {
        let mut candidate = minter.working_copy()?;
        let stamped = stamp_all(&mut candidate, plan, epoch, events)
            .map_err(|error| crate::stream::rebase(error, &origins))?;
        *minter = candidate;
        return Ok((stamped.events, stamped.outstanding));
    }
    let stamped = stamp_all(minter, plan, epoch, events)
        .map_err(|error| crate::stream::rebase(error, &origins))?;
    Ok((stamped.events, stamped.outstanding))
}

/// The compiled note producer and the range its book holds, or none and zero.
fn compiled_capacity(plan: &CompiledPlan) -> (Option<crate::identity::ProducerId>, u32) {
    let compiled_producer = plan.compiled_note_producer();
    let capacity = compiled_producer
        .and_then(|producer| {
            plan.note_producer_ranges()
                .get(usize::from(producer.as_u16()))
        })
        .map_or(0, |range| range.get());
    (compiled_producer, capacity)
}

/// A placed compiled payload as the commit walk reads it: note edges carry their address.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StampPayload {
    CrossingGate(crate::render::ScopedParameterRestore),
    Controller(crate::controller::ControllerChange),
    SetParameter {
        slot: crate::plan::ParameterSlot,
        value: crate::quantities::ParameterValue,
    },
    NoteOn {
        note: NoteAddress,
        velocity: crate::quantities::Velocity,
        articulation: crate::articulation::PreparedVoiceArticulation,
    },
    NoteOff {
        note: NoteAddress,
    },
    Expression {
        note: NoteAddress,
        expression: crate::controller::NoteExpression,
    },
    Bend {
        note: NoteAddress,
        cents: crate::quantities::Cents,
    },
}

/// One placed event of either input family, as the commit walk reads it.
pub(crate) trait StampSource: Copy {
    /// The engine time the event is placed at.
    fn stamp_time(self) -> SampleTime;
    /// What it does, with its note address.
    fn stamp_payload(self) -> StampPayload;
}

impl StampSource for CompiledEvent {
    fn stamp_time(self) -> SampleTime {
        self.time()
    }

    fn stamp_payload(self) -> StampPayload {
        match self.payload() {
            CompiledPayload::Controller(change) => StampPayload::Controller(change),
            CompiledPayload::SetParameter { slot, value } => {
                StampPayload::SetParameter { slot, value }
            }
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity,
            } => StampPayload::NoteOn {
                note: NoteAddress::keyed(slot, key),
                velocity,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
            CompiledPayload::NoteOff { slot, key } => StampPayload::NoteOff {
                note: NoteAddress::keyed(slot, key),
            },
            CompiledPayload::Expression {
                slot,
                key,
                expression,
            } => StampPayload::Expression {
                note: NoteAddress::keyed(slot, key),
                expression,
            },
            CompiledPayload::Bend { slot, key, cents } => StampPayload::Bend {
                note: NoteAddress::keyed(slot, key),
                cents,
            },
        }
    }
}

/// [`stamp_into`] with the steal count kept.
pub(crate) fn stamp_all<M: StampMinter>(
    minter: &mut M,
    plan: &CompiledPlan,
    epoch: StreamEpoch,
    events: &[CompiledEvent],
) -> Result<Stamped, SchedulePrepareError> {
    let mut sounding = validate_keyed_pass_one(plan, events)?;

    groups::preflight(
        &mut sounding,
        plan,
        events
            .iter()
            .copied()
            .map(|event| (event.time().as_u64(), event.stamp_payload())),
    )?;
    drop(sounding);
    commit(minter, plan, epoch, events)
}

/// Pass one of [`stamp_all`]: validate keyed note pairing and stealing displacement before
/// minting any identities. Exposed crate-internally so regression tests can inspect the exact
/// production pass-one state.
fn validate_keyed_pass_one(
    plan: &CompiledPlan,
    events: &[CompiledEvent],
) -> Result<OpenNotes<()>, SchedulePrepareError> {
    let expected = plan.id();
    let (compiled_producer, _) = compiled_capacity(plan);

    // Pass one: everything that can refuse, before a mint. A foreign **parameter** slot is
    // deliberately not refused here: the renderer filters and counts it, which is the
    // documented post-swap behaviour ADR-0043 wants and which `lowering` asserts.
    let mut sounding = storage::validation_book(plan, ScheduleEventCount::new(events.len()))?;
    for (event_index, event) in events.iter().copied().enumerate() {
        match event.payload() {
            CompiledPayload::SetParameter { .. } | CompiledPayload::Controller(_) => {}
            CompiledPayload::NoteOn { slot, key, .. } => {
                if slot.plan() != expected {
                    return Err(SchedulePrepareError::ForeignPlan {
                        event_index,
                        expected,
                        actual: slot.plan(),
                    });
                }
                if compiled_producer.is_none() {
                    return Err(SchedulePrepareError::NoCompiledNoteProducer { event_index });
                }
                // Record global over-emission so the complete pairing walk can finish.
                // Group preflight follows it; without groups, pass two's minter reports
                // over-emission or erosion from its actual remaining generations.
                let now = event.time().as_u64();
                if sounding.open_for_plan_with::<storage::Fixed>(
                    now,
                    NoteAddress::keyed(slot, key),
                    (),
                    Some(plan),
                )? == Opened::Refused
                {
                    sounding.record_at_with::<storage::Fixed>(
                        now,
                        NoteAddress::keyed(slot, key),
                        (),
                    )?;
                }
            }
            CompiledPayload::NoteOff { slot, key } => {
                if slot.plan() != expected {
                    return Err(SchedulePrepareError::ForeignPlan {
                        event_index,
                        expected,
                        actual: slot.plan(),
                    });
                }
                if sounding.close(event.time().as_u64(), slot, key) == Closed::Unmatched {
                    return Err(SchedulePrepareError::UnmatchedRelease { event_index });
                }
            }
            CompiledPayload::Bend { slot, key, .. }
            | CompiledPayload::Expression { slot, key, .. } => {
                if slot.plan() != expected {
                    return Err(SchedulePrepareError::ForeignPlan {
                        event_index,
                        expected,
                        actual: slot.plan(),
                    });
                }
                let now = event.time().as_u64();
                if sounding.find(now, slot, key).is_none() && !sounding.taken(slot, key) {
                    return Err(SchedulePrepareError::UnmatchedExpression { event_index });
                }
            }
        }
    }
    Ok(sounding)
}

/// Pass two of [`stamp_all`], and the whole walk of the exact family: mint, pair, steal and
/// displace, for a placed list of either input family.
///
/// **One body for both families.** The keyed list reaches it with reference-free addresses
/// and pairs newest first by slot and key, exactly as before; the exact list reaches it with
/// each edge's reference, and the same book then pairs that note alone. Exact admission runs
/// this walk against a fresh partition before any stream is placed, and exact preparation
/// runs it again against the control's working copy, so the rule a stream was admitted under
/// is the rule it is stamped under — fade displacement and steal accounting included.
pub(crate) fn commit<M: StampMinter, E: StampSource>(
    minter: &mut M,
    plan: &CompiledPlan,
    epoch: StreamEpoch,
    events: &[E],
) -> Result<Stamped, SchedulePrepareError> {
    let (compiled_producer, _) = compiled_capacity(plan);

    // Pass two: mint. **A release frees its index here**, which is what makes a producer's
    // declared range its *polyphony* rather than the note count of a whole piece. The
    // renderer does not see this: it keeps its own registry, written by the events in the
    // order it applies them, so an index reissued below is still resolvable at both of the
    // occurrences that used it.
    let (mut open, buffers) = storage::commit_storage(plan, ScheduleEventCount::new(events.len()))?;
    let storage::CommitBuffers {
        mut stamped,
        mut deferred,
        mut scratch,
        mut positions,
        mut outstanding,
    } = buffers;
    let mut released_after_steal = 0_usize;
    let mut expressions_after_steal = 0_usize;
    let mut stole = false;
    // A released note's index is freed in the minter when its **displaced** release lands,
    // not when the release is placed: a stolen-in note ends `fade` frames after its authored
    // release, and freeing the index early let a later note-on mint onto a voice whose
    // deferred start then clobbered it. An independent read found it.
    let stamp = |time: SampleTime, payload: EventPayload| {
        TimedEvent::new(
            EventEnvelope::new(epoch, time, TimeSource::Compiled),
            payload,
        )
    };
    for (event_index, event) in events.iter().copied().enumerate() {
        let time = event.stamp_time();
        let now = time.as_u64();
        deferred.retain(|(ends, identity)| {
            if *ends <= now {
                minter.release(*identity);
                false
            } else {
                true
            }
        });
        match event.stamp_payload() {
            StampPayload::CrossingGate(restore) => storage::push(
                &mut stamped,
                stamp(time, EventPayload::ScopedRestore(restore)),
                "stamped events",
            )?,
            StampPayload::Controller(change) => storage::push(
                &mut stamped,
                stamp(time, EventPayload::Controller(change)),
                "stamped events",
            )?,
            StampPayload::SetParameter { slot, value } => {
                storage::push(
                    &mut stamped,
                    stamp(time, EventPayload::SetParameter { slot, value }),
                    "stamped events",
                )?;
            }
            StampPayload::NoteOn {
                note,
                velocity,
                articulation,
            } => {
                let NoteAddress { slot, key, .. } = note;
                let Some(producer) = compiled_producer else {
                    return Err(SchedulePrepareError::NoCompiledNoteProducer { event_index });
                };
                groups::check(&open, plan, producer, now, slot).map_err(|source| {
                    SchedulePrepareError::Identity {
                        event_index,
                        source,
                    }
                })?;
                let mint = |minter: &mut M| {
                    minter.mint_keyed(producer, slot, key).map_err(|source| {
                        SchedulePrepareError::Identity {
                            event_index,
                            source,
                        }
                    })
                };
                // The book decides; the minter is told. Placed **before** the mint so the
                // taken index is the free one the mint takes: with every index held it is
                // the only one, which is what puts the new note on the taken voice.
                let placeholder = crate::identity::NoteIdentity::placeholder(minter.table_id());
                match open.open_for_plan_with::<storage::Fixed>(
                    now,
                    note,
                    placeholder,
                    Some(plan),
                )? {
                    Opened::Refused | Opened::Admitted => {
                        // `Refused` is the minter's over-emission, reported with its cause.
                        let identity = mint(minter)?;
                        open.retag_newest(identity);
                        storage::push(
                            &mut stamped,
                            stamp(
                                time,
                                EventPayload::Note {
                                    identity,
                                    edge: NoteEdge::On {
                                        slot,
                                        key,
                                        velocity,
                                        articulation,
                                    },
                                },
                            ),
                            "stamped events",
                        )?;
                    }
                    Opened::Stole(victim) => {
                        stole = true;
                        minter.release(victim.tag);
                        let identity = mint(minter)?;
                        open.retag_newest(identity);
                        let shape =
                            OpenNotes::steal_shape(plan.stealing_for(slot), &victim, slot, key);
                        let retrigger = shape == StealShape::Retrigger;
                        let fade = match shape {
                            StealShape::Retrigger => crate::time::FrameCount::ZERO,
                            StealShape::FadeThenStart(fade) => fade,
                        };
                        if retrigger || fade == crate::time::FrameCount::ZERO {
                            // ADR-0058 clause 4's `SameNote` retrigger — and a zero fade,
                            // which is the same shape: the held note ends and the new one
                            // starts at one position, an edge down and an edge up at one
                            // frame, so the envelope attacks from where it stood.
                            if retrigger {
                                storage::push(
                                    &mut stamped,
                                    stamp(
                                        time,
                                        EventPayload::Note {
                                            identity: victim.tag,
                                            edge: NoteEdge::Off,
                                        },
                                    ),
                                    "stamped events",
                                )?;
                            } else {
                                storage::push(
                                    &mut stamped,
                                    stamp(
                                        time,
                                        EventPayload::Fade {
                                            identity: victim.tag,
                                            frames: fade,
                                        },
                                    ),
                                    "stamped events",
                                )?;
                                storage::push(
                                    &mut stamped,
                                    stamp(time, EventPayload::Reset { identity }),
                                    "stamped events",
                                )?;
                            }
                            storage::push(
                                &mut stamped,
                                stamp(
                                    time,
                                    EventPayload::Note {
                                        identity,
                                        edge: NoteEdge::On {
                                            slot,
                                            key,
                                            velocity,
                                            articulation,
                                        },
                                    },
                                ),
                                "stamped events",
                            )?;
                        } else {
                            let starts = time.checked_add(fade).map_err(|_| {
                                SchedulePrepareError::StealUnrepresentable { event_index }
                            })?;
                            storage::push(
                                &mut stamped,
                                stamp(
                                    time,
                                    EventPayload::Fade {
                                        identity: victim.tag,
                                        frames: fade,
                                    },
                                ),
                                "stamped events",
                            )?;
                            storage::push(
                                &mut stamped,
                                stamp(starts, EventPayload::Reset { identity }),
                                "stamped events",
                            )?;
                            storage::push(
                                &mut stamped,
                                stamp(
                                    starts,
                                    EventPayload::Note {
                                        identity,
                                        edge: NoteEdge::On {
                                            slot,
                                            key,
                                            velocity,
                                            articulation,
                                        },
                                    },
                                ),
                                "stamped events",
                            )?;
                        }
                    }
                }
            }
            StampPayload::NoteOff { note } => match open.close_at(now, note) {
                Closed::Paired(note) => {
                    let ends = time
                        .checked_add(note.delay)
                        .map_err(|_| SchedulePrepareError::StealUnrepresentable { event_index })?;
                    storage::push(
                        &mut deferred,
                        (ends.as_u64(), note.tag),
                        "deferred releases",
                    )?;
                    storage::push(
                        &mut stamped,
                        stamp(
                            ends,
                            EventPayload::Note {
                                identity: note.tag,
                                edge: NoteEdge::Off,
                            },
                        ),
                        "stamped events",
                    )?;
                }
                // ADR-0058 clause 5: the note this release names was ended by a steal, so
                // the release is dropped here — a named transformation, counted — rather
                // than reaching the loop as an orphan.
                Closed::DroppedAfterSteal(_) => {
                    released_after_steal = released_after_steal.saturating_add(1);
                }
                // Pass one proved this pairing exists — for the exact family, admission's
                // walk of this same body did — so the branch is unreachable rather than
                // tolerated, and it is written as a refusal anyway, because a silent
                // `continue` would drop an event ADR-0001 clause 16 forbids dropping.
                Closed::Unmatched => {
                    return Err(SchedulePrepareError::UnmatchedRelease { event_index });
                }
            },
            // `SOUND-INV-021`'s bend, resolved to the occurrence as a release is and displaced
            // with a note that took a voice, so it never precedes the start it moves. A bend
            // for a note a steal ended is dropped and counted with that note's release.
            StampPayload::Bend { note, cents } => match open.find_at(now, note) {
                Some(found) => {
                    let at = time
                        .checked_add(found.delay)
                        .map_err(|_| SchedulePrepareError::StealUnrepresentable { event_index })?;
                    storage::push(
                        &mut stamped,
                        stamp(
                            at,
                            EventPayload::Bend {
                                identity: found.tag,
                                cents,
                            },
                        ),
                        "stamped events",
                    )?;
                }
                None if open.taken_at(note) => {
                    expressions_after_steal = expressions_after_steal.saturating_add(1);
                }
                None => {
                    return Err(SchedulePrepareError::UnmatchedExpression { event_index });
                }
            },
            StampPayload::Expression { note, expression } => match open.find_at(now, note) {
                Some(found) => {
                    let at = time
                        .checked_add(found.delay)
                        .map_err(|_| SchedulePrepareError::StealUnrepresentable { event_index })?;
                    storage::push(
                        &mut stamped,
                        stamp(
                            at,
                            EventPayload::Expression {
                                identity: found.tag,
                                expression,
                            },
                        ),
                        "stamped events",
                    )?;
                }
                None if open.taken_at(note) => {
                    expressions_after_steal = expressions_after_steal.saturating_add(1);
                }
                None => {
                    return Err(SchedulePrepareError::UnmatchedExpression { event_index });
                }
            },
        }
    }

    if stole {
        // A steal's expansion lands `fade` frames after its note-on, past later source
        // events; the list is put back in time order, stably, so equal-time events keep the
        // order they were stamped in — a reset before the note it makes room for.
        storage::stable_sort(&mut stamped, &mut scratch)?;
        // ADR-0058 clause 7: the expansion is charged where the source events were, against
        // the compiled share, so a steal cannot put more into a quantum than the share admits.
        for event in &stamped {
            storage::push(
                &mut positions,
                PlanPosition::new(event.envelope().time().as_u64()),
                "steal share positions",
            )?;
        }
        crate::admit::admit_linear(&positions, plan.compiled_event_share())
            .map_err(|source| SchedulePrepareError::StealsOverrunShare { source })?;
    }

    for (_, identity) in deferred {
        minter.release(identity);
    }

    // What the list never paired is exactly what this schedule still reserves in the
    // allocator: every paired release has freed its index by now, at its displaced time.
    // ADR-0050 clause 3 has the control release this set into the working copy it stamps a
    // replacement against, so the outgoing schedule and the candidate never compete.
    for note in &open.entries {
        if note.ends.is_none() {
            storage::push(&mut outstanding, note.tag, "outstanding identities")?;
        }
    }
    Ok(Stamped {
        events: stamped,
        outstanding,
        released_after_steal,
        expressions_after_steal,
    })
}

impl AdmittedCompiledStream {
    /// Actual retained event capacity, excluding this inline stream header.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, ScheduleStorageError> {
        storage::bytes::<PlanEvent>(self.events.capacity())
    }
}

#[cfg(feature = "mixed-transfer-rehearsal")]
impl AdmittedCompiledStream {
    pub(crate) fn owned_heap_bytes(&self) -> Option<crate::quantities::PreparedBytes> {
        let bytes = self.events.capacity().checked_mul(size_of::<PlanEvent>())?;
        Some(crate::quantities::PreparedBytes::measured(
            u64::try_from(bytes).ok()?,
        ))
    }
}

#[cfg(test)]
mod storage_original;
#[cfg(test)]
mod storage_tests;

#[cfg(test)]
use crate as engine;
#[cfg(test)]
#[path = "../tests/support/schedule_storage_fixture.rs"]
pub(crate) mod storage_fixture;
