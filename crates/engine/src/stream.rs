//! The stream's preparation and identity-owning half.
//!
//! [ADR-0050](../../../plans/v2/decisions/ADR-0050-transport-activation.md) clause 9 gives a
//! stream two owners. Preparation runs off-thread. ADR-0072 permits only the bounded live
//! offers in `stream/live.rs` on its exclusive immutable audition callback. This owns the current
//! anchor, the identity **minter**, and the building of anything a schedule needs; the
//! [`PreparedRenderer`] owns the clock, the carries, node state, the live-note registry, and
//! adoption.
//!
//! # Why the split exists at all
//!
//! Building a compiled schedule allocates and mints, so it cannot run on the audio thread.
//! Adopting one must run there, because only the audio thread knows which quantum is next.
//! While both halves lived in one struct, a schedule could only be prepared before the
//! stream started — `CompiledEventScheduler::prepare` needed `&mut PreparedRenderer` — which
//! is exactly why a seek during playback was unimplementable.
//!
//! The state was already split in fact: `PreparedRenderer` documented its minter as "off the
//! audio thread" and its registry as "the audio thread's half" while holding both. This
//! module gives that division an owner; ADR-0072 defines the later audition exception.
//!
//! # Ordinary pair construction and its crossed-pair check
//!
//! [`StreamControl::open`] issues the epoch, builds the ordinary minter, and prepares the
//! renderer against **that** minter's table identity, so the two halves it returns answer to
//! each other. The renderer's foreign filter compares an occurrence's table against its
//! registry's; two identities there would make every one of the stream's own events look
//! foreign.
//!
//! **It does not prevent a caller crossing two ordinary streams' halves**, and an independent
//! review was right that an earlier revision of this comment claimed otherwise. Two halves are
//! two values, so nothing in the type system stops someone pairing one stream's control with
//! another's renderer. That pairing is refused where it becomes wrong: a schedule carries the
//! epoch of the control that stamped it, and `CompiledEventScheduler::render` refuses a
//! renderer whose epoch or prepared table differs. The refusal is the whole schedule, rather
//! than each of its
//! events discarded as stale, which is the difference between a diagnosable error and a
//! silent nothing. [`MixedJoinedStream::open`] separately prepares two disjoint range owners
//! from one target binding. It can seal one private initial schedule off-thread but exposes
//! no production mixed offer or rendering operation. ADR-0078's default-off
//! `mixed-transfer-rehearsal` feature adds a non-shipping host-owned transfer rehearsal
//! over that initial schedule; `PerformanceIngress::prepare` still refuses a mixed plan.

#[cfg(test)]
mod table_tests;

pub(crate) mod crossing;
mod storage;
pub use storage::TransportActivationStorageQuote;
mod live;
mod mixed;
#[cfg(feature = "mixed-transfer-rehearsal")]
pub use mixed::{
    MixedActivationAdopted, MixedActivationCollectError, MixedActivationCollectRefusal,
    MixedActivationKind, MixedActivationLoop, MixedActivationOffer, MixedActivationOutcome,
    MixedActivationPrepareError, MixedActivationReceipt, MixedActivationRefusal,
    MixedActivationRetired, MixedActivationSlot, MixedBridgeAbandonRefusal, MixedBridgeArmed,
    MixedBridgeCommitRefusal, MixedBridgeCompiledCut, MixedBridgeControl, MixedBridgeError,
    MixedBridgeFault, MixedBridgeJoinError, MixedBridgeJoinParts, MixedBridgeJoinRefusal,
    MixedBridgeLifted, MixedBridgeOutcome, MixedBridgePanicEnd, MixedBridgePanicRefusal,
    MixedBridgePanicked, MixedBridgeReport, MixedBridgeResetAudio, MixedBridgeResetEnd,
    MixedBridgeResetForeignPort, MixedBridgeResetLiveRefusal, MixedBridgeResetOwner,
    MixedBridgeResetPhase, MixedBridgeResetReceipt, MixedBridgeResetRefusal,
    MixedBridgeResetRefused, MixedBridgeResetRenderError, MixedBridgeResetRetired,
    MixedBridgeResetState, MixedBridgeRetiredControl, MixedBridgeRetiredJoinRefusal,
    MixedBridgeRetiredTeardown, MixedBridgeSealRefusal, MixedBridgeSealRefused,
    MixedBridgeStopAccepted, MixedBridgeStopRefusal, MixedBridgeTeardown, MixedBridgeWait,
    MixedCommandPlace, MixedContinuationOutcome, MixedContinuationPacket,
    MixedContinuationPrepareError, MixedContinuationRecovery, MixedContinuationRefusal,
    MixedContinuationRetired, MixedControllerWrite, MixedKeyUpHandle, MixedKeyUpRetired,
    MixedOnsetRefusal, MixedPublication, MixedPublicationFault, MixedPublicationGate,
    MixedPublicationPublishError, MixedPublicationReceiver, MixedPublicationRefusal,
    MixedPublicationSender, MixedPumpStep, MixedRetiredHandle, MixedSourceBend,
    MixedSourceController, MixedSourceCustody, MixedSourceFault, MixedSourceHandoff,
    MixedSourceKeyUp, MixedSourceNoteOn, MixedSourcePacketId, MixedSourcePacketIdError, MixedSplit,
    MixedStaged, MixedTransferArmError, MixedTransferArmRefusal, MixedTransferArmed,
    MixedTransferAudio, MixedTransferAudioPort, MixedTransferBendApplied, MixedTransferBendRefused,
    MixedTransferBudgetQueue, MixedTransferCollectError, MixedTransferCommand,
    MixedTransferCommandId, MixedTransferConsumer, MixedTransferControl, MixedTransferControlPort,
    MixedTransferControllerApplied, MixedTransferControllerRefused, MixedTransferCustody,
    MixedTransferFault, MixedTransferFence, MixedTransferHandleState, MixedTransferHeldCount,
    MixedTransferJoinError, MixedTransferJoinParts, MixedTransferJoinRefusal, MixedTransferLifted,
    MixedTransferOutcome, MixedTransferOwnerRefusal, MixedTransferPanicEnd,
    MixedTransferPanicRefused, MixedTransferPanicState, MixedTransferPanicked,
    MixedTransferPedalDown, MixedTransferPedalRefused, MixedTransferPlaces, MixedTransferProducer,
    MixedTransferPublicationUsage, MixedTransferQueue, MixedTransferQueueBacking,
    MixedTransferQueueStorageError, MixedTransferQueueStorageQuote, MixedTransferRefusal,
    MixedTransferRenderError, MixedTransferReport, MixedTransferResourceUsage, MixedTransferResult,
    MixedTransferScopeCount, MixedTransferSnapshotFault, MixedTransferSources,
    MixedTransferSourcesError, MixedTransferStreamFault, MixedTransferSubmitError,
    MixedTransferTeardown,
};
pub use mixed::{
    MixedArmStorageQuote, MixedEffectiveTimeError, MixedEffectiveTiming, MixedHistoryCandidate,
    MixedHistoryPrepareError, MixedHistoryStorageQuote, MixedInitialPrepareError,
    MixedInitialStorageQuote, MixedJoinedPrepared, MixedJoinedStream, MixedStampPrepareError,
    MixedStampStorageQuote, MixedStampedCandidate, MixedStreamAudio, MixedStreamControl,
    MixedStreamOpenError, MixedStreamStorageQuote, MixedSuffixCandidate, MixedSuffixPrepareError,
    MixedSuffixStorageQuote,
};

use std::sync::Arc;

use thiserror::Error;

use crate::diagnostics::CompileError;
use crate::identity::{IdentityTable, NoteIdentity, ProducerId};
use crate::plan::{CompiledPlan, PlanId};
use crate::quantities::HeldNoteCount;
use crate::render::PreparedRenderer;
use crate::schedule::{AdmittedCompiledStream, NoteAddress, SchedulePrepareError, StampPayload};
use crate::time::{Located, PlanPosition, SampleTime, StreamAnchor, StreamEpoch, issue_epoch};
use crate::transport::{ActivationSequence, LoopInterval, TransportActivation};

/// One repeating pass of a loop, as admitting one has to judge it.
///
/// Two quantities from one walk of one interval, answering to two records. They are carried
/// together rather than returned separately because they must describe the **same** pass: a
/// density refusal computed over one set of events and a polyphony refusal computed over
/// another would disagree without anything being able to say so.
struct RepeatingPass {
    /// Every event position inside the interval, which the window scan slides over.
    positions: Vec<PlanPosition>,
    /// The most note contracts the pass holds open at one instant.
    peak: crate::quantities::HeldNoteCount,
}

/// What a caller asks an activation to do.
///
/// Grouped because the values are one intent and are checked against each other: a position
/// without a time is not a seek.
///
/// **What a candidate supersedes is not here, and that is deliberate.** The control issues
/// it from the sequence it last promoted, so a caller cannot name one. A candidate built
/// between adoption and collection then necessarily carries the stale value and is refused
/// at the offer — which is what closes ADR-0050 clause 6's window without the control having
/// to observe an acceptance it cannot see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ActivationRequest {
    /// The engine time the caller asks for. Adoption snaps it forward to a quantum boundary.
    pub at: SampleTime,
    /// The plan position the transport moves to. **Not** snapped: moving it would seek
    /// somewhere other than where the caller asked.
    pub position: PlanPosition,
    /// The requested loop. It is admitted off-thread, but ADR-0055 refuses it at the
    /// runtime offer until sample-exact wrapping exists.
    pub loop_interval: Option<LoopInterval>,
}

/// Why an activation could not be built.
///
/// Every one of these is off the audio thread and leaves the stream untouched, which is
/// ADR-0050 clause 3's "failure leaves everything as it was" made structural: the working
/// copy is dropped and the authoritative table never saw a mint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ActivationBuildError {
    #[error(transparent)]
    Storage(#[from] crate::schedule::ScheduleStorageError),
    /// Cold identity-copy storage could not be reserved; no state was published.
    #[error(transparent)]
    IdentityStorage(#[from] crate::identity::IdentityStorageError),
    #[error("crossing gate expansion has invalid admitted group geometry")]
    CrossingGateLayout,
    #[error("crossing gate expansion exceeds the compiled event share: {source}")]
    CrossingGateShare {
        source: crate::admit::AdmissionError,
    },
    #[error("note-context trigger history for {slot:?} is not zero")]
    NoteContextHistory { slot: crate::plan::ParameterSlot },
    /// A note slot's gate is not a prepared parameter target, so its omitted crossing
    /// release has no row to carry its gate write.
    ///
    /// ADR-0051 clause 5 keeps that write when the note contract is dropped, and it needs a
    /// prepared row to carry it. Today's envelope exposes its gate as a parameter — the note
    /// control and the parameter are the same control — so a conforming plan does not reach
    /// this. It is a refusal rather than a skip because the alternative is silently losing the
    /// only event that could lower the gate.
    #[error("note slot {slot:?} at event {event_index} has no prepared gate parameter")]
    NoteGateNotPrepared {
        /// Which event in the caller's admitted stream.
        event_index: usize,
        /// The note slot whose gate is unprepared.
        slot: crate::plan::NoteSlot,
    },
    /// This stream has adopted a live ingress store, which ADR-0050 clause 8 puts outside
    /// this contract.
    ///
    /// Clause 5's boundary mass release ends every sounding note by freeing its index, and
    /// a live note's release hold is only discharged by the release that redeems it. An
    /// activation over an open live note would therefore leave the ingress queue reserving
    /// a slot for an event that can no longer exist. The clause scopes activation to a
    /// stream whose note producers are compiled; this is that scope refusing rather than
    /// leaking.
    #[error(
        "this stream is served by {store}, and ADR-0050 clause 8 scopes activation to compiled \
         producers"
    )]
    LiveIngressAdopted {
        /// The store this stream adopted.
        store: crate::ingress::IngressStoreId,
    },
    /// The stream has no schedule yet, so there is nothing to offer a candidate to.
    ///
    /// And none can be prepared while this candidate exists: preparation stamps against the
    /// authoritative minter, which an outstanding candidate holds still. Building one here
    /// would produce a value whose only legal next step is withdrawal.
    #[error("this stream has no schedule yet, so an activation has nothing to replace")]
    NoSchedule,

    /// The stream was admitted against a different plan.
    #[error("the stream belongs to {actual}, but this control renders {expected}")]
    ForeignPlan {
        /// The control's plan.
        expected: PlanId,
        /// The stream's.
        actual: PlanId,
    },

    /// The activation sequence space is spent.
    #[error("the activation sequence space is exhausted for this stream")]
    SequenceExhausted,

    /// The requested time has no quantum boundary at or after it.
    ///
    /// The effective point is the first boundary at or after `max(requested, clock)`, so a
    /// request in the last non-boundary frames of engine time has none. Refused here rather
    /// than at the boundary: an accepted candidate whose effective point cannot be computed
    /// occupies the exchange forever, and a wedged slot looks exactly like a stream that is
    /// simply not there yet.
    #[error("no quantum boundary exists at or after {at}")]
    BoundaryUnrepresentable {
        /// The requested engine time.
        at: SampleTime,
    },

    /// An admitted position has no representable engine time.
    #[error("event {event_index} at {position} has no representable engine time")]
    TimeUnrepresentable {
        /// Position in the admitted list.
        event_index: usize,
        /// The position that could not be placed.
        position: PlanPosition,
    },

    /// The loop is not admissible: the pass a wrap would replay exceeds a compiled bound.
    ///
    /// Two bounds from two records. ADR-0046 clause 4 checks the periodic extension of
    /// `[start, end)` against a sliding `Q`-frame window; `SOUND-INV-017` bounds the notes
    /// that pass holds at once by the compiled producer's admitted range. ADR-0050 clause 3
    /// wants the interval **already admitted** when it becomes an offer candidate, and
    /// `LoopInterval::new` proves only that the interval is positive — so without these a
    /// caller could activate a loop whose first wrap then faults at publication or
    /// over-emits, either of which ends the stream rather than refusing the state change. An
    /// independent review found the density gap; a design consultation for the wrap slice
    /// found the polyphony one.
    #[error("the loop {start}..{end} is not admissible: {source}")]
    Loop {
        /// The loop's first frame.
        start: PlanPosition,
        /// Its exclusive end.
        end: PlanPosition,
        /// Which of the two bounds the repeating pass exceeded.
        source: crate::admit::AdmissionError,
    },

    /// An occurrence the control believed the schedule in force reserved does not.
    ///
    /// The set is released into the working copy so the two schedules never compete for a
    /// producer's range; an entry that names no live note means the control's record and the
    /// allocator disagree, which is a defect in this crate rather than in a caller's plan.
    /// Refusing names it where it happened instead of letting it reappear later as an
    /// over-emission that blames the wrong list.
    #[error("the outstanding occurrence {identity:?} resolves as {resolution:?}, not live")]
    StaleReservation {
        /// The occurrence that did not resolve.
        identity: crate::identity::NoteIdentity,
        /// What the allocator says about it.
        resolution: crate::identity::Resolution,
    },

    /// Stamping refused the list.
    #[error("stamping the activation failed: {0}")]
    Stamp(#[from] SchedulePrepareError),
}

/// Why a retired activation could not be promoted.
///
/// Every variant leaves the control untouched. Promotion installs the anchor, the minter and
/// the outstanding set together, so a partial one would be worse than none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ActivationCollectError {
    /// A same-epoch candidate belongs to another prepared identity table.
    #[error("the activation table is {candidate}, but this control owns {stream}")]
    ForeignTable {
        candidate: crate::identity::TableId,
        stream: crate::identity::TableId,
    },
    /// The value was retired by another stream.
    #[error("the activation belongs to {candidate}, but this control is {stream}")]
    ForeignStream {
        /// The value's epoch.
        candidate: StreamEpoch,
        /// This control's.
        stream: StreamEpoch,
    },

    /// The value is a candidate rather than a retirement: it was never adopted.
    #[error("the activation was never adopted, so there is nothing to promote")]
    NotAdopted,

    /// The value is a retirement rather than a candidate: it cannot be withdrawn.
    ///
    /// Dropping one would destroy the only proof its control has that adoption happened,
    /// leaving it on its previous sequence with every later candidate refused as superseded.
    #[error("the activation was already adopted, so it is a retirement rather than a candidate")]
    AlreadyAdopted,

    /// Its sequence is at or behind what this control has already promoted.
    #[error("the activation is {candidate}, but {in_force} is already in force")]
    AlreadyPromoted {
        /// The value's sequence.
        candidate: ActivationSequence,
        /// What the control has already promoted.
        in_force: ActivationSequence,
    },
}

/// Refuse a note edge in a plan that declares no compiled note producer.
///
/// The suffix's edges are checked by `stamp_into`, but the history's never reach it — so
/// without this a plan with a playable node and no producer could build an activation whose
/// suffix was derived from edges nothing was entitled to emit, while preparing the very same
/// stream refused it. An independent review found the asymmetry. The index is the caller's
/// own, because history events are not rebased.
fn require_note_producer(
    plan: &CompiledPlan,
    event_index: usize,
) -> Result<(), ActivationBuildError> {
    if plan.compiled_note_producer().is_some() {
        return Ok(());
    }
    Err(ActivationBuildError::Stamp(
        SchedulePrepareError::NoCompiledNoteProducer { event_index },
    ))
}

/// Record a note edge's effect on the gate it moves, in the same history a parameter writes.
///
/// Every prepared row aliasing that physical gate is written, so two parameters addressing one
/// `(node, control)` cannot end up disagreeing about it.
fn write_gate(
    values: &mut [Option<crate::quantities::ParameterValue>],
    gate_rows: &[Vec<usize>],
    slot: crate::plan::NoteSlot,
    value: crate::quantities::ParameterValue,
) {
    let Some(rows) = gate_rows.get(slot.index()) else {
        return;
    };
    for row in rows {
        if let Some(entry) = values.get_mut(*row) {
            *entry = Some(value);
        }
    }
}

/// Record a note-on's **magnitudes** in that same history.
///
/// ADR-0051's rule is that a target carries the last write before the destination, and since
/// `SOUND-INV-021` a note-on writes more than its gate. Without this, seeking into a sounding
/// note restores the gate and leaves the pitch at the value the node was *prepared* with — the
/// note would resume, audibly, as a different note.
///
/// Written through the prepared rows the magnitude's physical `(node, control)` resolves to,
/// exactly as [`write_gate`] does and for the same aliasing reason.
fn write_magnitudes(
    values: &mut [Option<crate::quantities::ParameterValue>],
    plan: &crate::plan::CompiledPlan,
    slot: crate::plan::NoteSlot,
    key: crate::quantities::MidiNote,
    velocity: crate::quantities::Velocity,
) {
    let targets = plan.parameter_targets();
    for magnitude in plan.note_magnitudes_of(slot) {
        // ADR-0026: a trigger is an edge, not a value to restore. The note this history
        // entry started is cut at the boundary by clause 5's mass release, whose gate-down
        // lowers the trigger rows beside the gate's (`gate_rows`), so the sampler starts
        // the seek silent rather than mid-sample.
        if magnitude.magnitude == crate::node::NoteMagnitude::Trigger {
            continue;
        }
        let Some(value) = plan.magnitude_value(magnitude, key, velocity) else {
            continue;
        };
        for (index, target) in targets.iter().enumerate() {
            if target.node == magnitude.node
                && target.control == magnitude.control
                && let Some(entry) = values.get_mut(index)
            {
                *entry = Some(value);
            }
        }
    }
}

/// Prepared gate and trigger rows addressed by each playable note slot.
/// Both exclusive and mixed history use this physical mapping off-thread.
///
/// ADR-0051 clause 3: a note edge and a `SetParameter` can address one physical
/// `(node, control)`. A plan currently lowers one target per physical pair; a
/// future aliasing node must define the last-write half before admission.
fn gate_rows(
    plan: &CompiledPlan,
) -> Result<Vec<Vec<usize>>, crate::schedule::ScheduleStorageError> {
    use crate::schedule::storage as arrays;
    let targets = plan.parameter_targets();
    let mut rows = arrays::reserve(plan.note_targets().len(), "note gate rows")?;
    for (index, note) in plan.note_targets().iter().enumerate() {
        let slot = crate::plan::NoteSlot::new(plan.id(), index);
        let magnitudes = plan.note_magnitudes_of(slot);
        let is_gate = |target: &crate::plan::ParameterTarget| {
            (target.node == note.node && target.control == note.control)
                || magnitudes.iter().any(|magnitude| {
                    magnitude.magnitude == crate::node::NoteMagnitude::Trigger
                        && magnitude.node == target.node
                        && magnitude.control == target.control
                })
        };
        let count = targets.iter().filter(|target| is_gate(target)).count();
        let mut gates = arrays::reserve(count, "note gate destinations")?;
        for (index, target) in targets.iter().enumerate() {
            if is_gate(target) {
                arrays::push(&mut gates, index, "note gate destinations")?;
            }
        }
        arrays::push(&mut rows, gates, "note gate rows")?;
    }
    Ok(rows)
}

/// Exact backing of the existing gate map, computed without constructing any row.
fn gate_rows_backing_bound(
    plan: &CompiledPlan,
) -> Result<crate::quantities::PreparedBytes, crate::schedule::ScheduleStorageError> {
    use crate::schedule::storage as arrays;
    let mut bytes = arrays::bytes::<Vec<usize>>(plan.note_targets().len())?;
    for (index, note) in plan.note_targets().iter().enumerate() {
        let slot = crate::plan::NoteSlot::new(plan.id(), index);
        let magnitudes = plan.note_magnitudes_of(slot);
        let count = plan
            .parameter_targets()
            .iter()
            .filter(|target| {
                (target.node == note.node && target.control == note.control)
                    || magnitudes.iter().any(|magnitude| {
                        magnitude.magnitude == crate::node::NoteMagnitude::Trigger
                            && magnitude.node == target.node
                            && magnitude.control == target.control
                    })
            })
            .count();
        bytes = arrays::add(bytes, arrays::bytes::<usize>(count)?)?;
    }
    Ok(bytes)
}

/// Rewrite a stamping error's event index from the suffix back to the admitted stream.
///
/// The suffix is built here — history dropped, crossing-note releases omitted — so an index
/// into it names nothing a caller can look at. Every variant that carries one is rewritten,
/// which is why this matches exhaustively rather than reaching for a field: a variant added
/// later with an index has to answer for itself here.
pub(crate) fn rebase(error: SchedulePrepareError, sources: &[usize]) -> SchedulePrepareError {
    let at = |index: usize| sources.get(index).copied().unwrap_or(index);
    match error {
        SchedulePrepareError::Phrase(crate::schedule::PhraseError::Unmatched {
            event_index,
            slot,
            key,
        }) => SchedulePrepareError::Phrase(crate::schedule::PhraseError::Unmatched {
            event_index: at(event_index),
            slot,
            key,
        }),
        SchedulePrepareError::Phrase(crate::schedule::PhraseError::Storage(_)) => error,
        SchedulePrepareError::UnmatchedRelease { event_index } => {
            SchedulePrepareError::UnmatchedRelease {
                event_index: at(event_index),
            }
        }
        SchedulePrepareError::NoCompiledNoteProducer { event_index } => {
            SchedulePrepareError::NoCompiledNoteProducer {
                event_index: at(event_index),
            }
        }
        SchedulePrepareError::Identity {
            event_index,
            source,
        } => SchedulePrepareError::Identity {
            event_index: at(event_index),
            source,
        },
        SchedulePrepareError::ForeignPlan {
            event_index,
            expected,
            actual,
        } => SchedulePrepareError::ForeignPlan {
            event_index: at(event_index),
            expected,
            actual,
        },
        SchedulePrepareError::BeforeAnchor {
            event_index,
            position,
            anchor,
        } => SchedulePrepareError::BeforeAnchor {
            event_index: at(event_index),
            position,
            anchor,
        },
        SchedulePrepareError::StealUnrepresentable { event_index } => {
            SchedulePrepareError::StealUnrepresentable {
                event_index: at(event_index),
            }
        }
        SchedulePrepareError::UnmatchedExpression { event_index } => {
            SchedulePrepareError::UnmatchedExpression {
                event_index: at(event_index),
            }
        }
        SchedulePrepareError::StealsOverrunShare { source } => {
            SchedulePrepareError::StealsOverrunShare { source }
        }
        SchedulePrepareError::TimeUnrepresentable {
            event_index,
            position,
        } => SchedulePrepareError::TimeUnrepresentable {
            event_index: at(event_index),
            position,
        },
        // No index to rewrite: the stream as a whole belongs to another plan, or the refusal
        // is about the control's own state rather than about any event.
        SchedulePrepareError::ForeignStream { .. }
        | SchedulePrepareError::GroupPlanBinding
        | SchedulePrepareError::CompiledRangeMismatch { .. }
        | SchedulePrepareError::CandidateOutstanding { .. }
        | SchedulePrepareError::SchedulerExists
        | SchedulePrepareError::IdentityStorage(_)
        | SchedulePrepareError::Storage(_) => error,
    }
}

/// The first quantum boundary at or after `at`, or `None` where engine time has none.
///
/// The same rule the audio thread applies to `max(requested, clock)`; the build uses it on
/// the requested time alone, which is the only half a caller can get wrong.
fn next_boundary(at: SampleTime) -> Option<SampleTime> {
    let quantum = u64::from(crate::time::QUANTUM_FRAMES);
    let remainder = at.as_u64() % quantum;
    if remainder == 0 {
        return Some(at);
    }
    at.as_u64()
        .checked_add(quantum - remainder)
        .map(SampleTime::new)
}

/// The off-thread half of one prepared stream.
///
/// Ordinary split streams keep this off-thread. ADR-0060's exclusive authored owner
/// takes both halves after preparation and uses this minter on its render thread;
/// it exposes no concurrent control or activation interface.
#[derive(Debug)]
#[must_use]
pub struct StreamControl {
    epoch: StreamEpoch,
    /// The same plan the renderer runs, shared rather than copied.
    ///
    /// Holding it is what lets a schedule be **built** without borrowing the renderer at
    /// all, which is the whole point of ADR-0050 clause 9: an off-thread builder cannot hold
    /// a shared borrow of a value the audio thread mutates, so a design that read the plan
    /// through the renderer would have split the ownership in name only.
    plan: Arc<CompiledPlan>,
    anchor: StreamAnchor,
    minter: IdentityTable,
    /// What the schedule **in force** left live in the allocator.
    ///
    /// The note-ons its own list never paired. ADR-0050 clause 3 releases exactly this set
    /// into the working copy a replacement is stamped against, so the two schedules never
    /// compete for a producer's range.
    ///
    /// It is held here rather than read from the scheduler because the scheduler is the
    /// audio thread's. An off-thread builder that borrowed it could not run while the stream
    /// renders, which would split the ownership in name only — clause 9's whole point, and
    /// the same defect an independent review found in `prepare`'s first shape.
    outstanding: Vec<NoteIdentity>,
    /// The sequence this control believes is in force: the last one it promoted.
    ///
    /// Every candidate supersedes it. Between adoption and collection it is stale, and that
    /// staleness is the mechanism rather than a flaw — a candidate built in that window
    /// names a superseded value and the offer refuses it.
    in_force: ActivationSequence,
    /// The highest sequence this control has issued.
    last_issued: ActivationSequence,
    /// Whether this stream's one schedule has been prepared.
    ///
    /// A stream has exactly one, because the exchange is what orders activations and two
    /// schedulers are two exchanges — a candidate accepted by each would be adopted twice.
    has_scheduler: bool,
    /// Candidates built and neither withdrawn nor collected.
    ///
    /// Each one holds a snapshot of the minter that promotion will install, so while any is
    /// outstanding the authoritative table may not move: a stamping committed in between
    /// would have its generations rewound by that promotion, and a later note could then be
    /// given an identity that is already live. An independent review found the rewind.
    live_candidates: usize,
    /// Live notes this control has minted and not yet released.
    ///
    /// **A transport activation may not happen while one is open**, and the reason is a
    /// leak rather than a taste: ADR-0050 clause 5's boundary mass release ends every
    /// sounding note through `IdentityTable::release_all`, which frees the index without
    /// passing through the ingress store. The store's release hold would then never be
    /// discharged — its note is gone, so no release can ever redeem it — and the queue
    /// would carry a permanent reservation for an event that can never arrive. ADR-0046
    /// clause 6 asks a mass release to redeem every affected hold atomically, and nothing
    /// does that yet.
    ///
    /// ADR-0050 clause 8 already scopes activation to a stream whose note producers are
    /// compiled, so this is that scope made executable rather than a new restriction. The
    /// refusal is what keeps it from being a silent leak.
    live_notes_open: HeldNoteCount,
    /// The ingress store this stream serves, latched on first use.
    ///
    /// One store per stream, refused rather than assumed: two stores for one producer each
    /// hold that producer's whole hold entitlement, so the pair admits twice what ADR-0046
    /// clause 6 partitioned, and a release offered to the wrong one spends a reservation it
    /// never made. The registry's own rule is the same shape — a second live store needs its
    /// own row and its own admitting ground.
    #[cfg_attr(
        not(feature = "simulated-ingress"),
        allow(
            dead_code,
            reason = "the offers that read it are the boundary ADR-0053 clause 5 asks for"
        )
    )]
    ingress_store: Option<crate::ingress::IngressStoreId>,
}

impl StreamControl {
    /// Retained backing for an exclusive loop control, including its plan view.
    pub(crate) fn loop_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, crate::looping::LoopPrepareError> {
        use crate::looping::LoopPrepareError;
        let outstanding = self
            .outstanding
            .capacity()
            .checked_mul(size_of::<NoteIdentity>())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(LoopPrepareError::Layout)?;
        let plan = self
            .plan
            .retained_view_backing_bytes()
            .map_err(|error| LoopPrepareError::Preparation(error.to_string()))?;
        let minter = self
            .minter
            .retained_backing_bytes()
            .map_err(|error| LoopPrepareError::Preparation(error.to_string()))?;
        plan.get()
            .checked_add(minter.get())
            .and_then(|n| n.checked_add(outstanding))
            .map(crate::quantities::PreparedBytes::measured)
            .ok_or(LoopPrepareError::Layout)
    }

    /// Open a stream, returning both halves.
    ///
    /// The epoch is issued here rather than inside the renderer because it identifies the
    /// **stream**, which is both halves, and because a value two constructors could produce
    /// is a value the two can disagree about.
    pub fn open(
        plan: CompiledPlan,
        anchor: StreamAnchor,
    ) -> Result<(Self, PreparedRenderer), CompileError> {
        Self::check_compiled_source(&plan)?;
        Self::open_authored(plan, anchor)
    }

    /// Open both halves over the caller's immutable admitted plan, without
    /// copying its nested owners. The caller must retain/charge its own view.
    pub fn open_shared(
        plan: Arc<CompiledPlan>,
        anchor: StreamAnchor,
    ) -> Result<(Self, PreparedRenderer), CompileError> {
        Self::check_compiled_source(&plan)?;
        Self::open_shared_in_epoch(plan, anchor, issue_epoch()?)
    }

    pub(crate) fn check_compiled_source(plan: &CompiledPlan) -> Result<(), CompileError> {
        if let Some(program) = plan
            .prepared_scripts()
            .iter()
            .find(|program| program.domain == crate::script::ScriptDomain::Note)
        {
            return Err(CompileError::Script {
                node: program.node,
                fault: crate::script::ScriptFault::NoteSourceRequired,
            });
        }
        Ok(())
    }

    /// Exclusive authored owner takes both fresh halves; no concurrent control interface.
    pub(crate) fn open_authored(
        plan: CompiledPlan,
        anchor: StreamAnchor,
    ) -> Result<(Self, PreparedRenderer), CompileError> {
        Self::open_in_epoch(plan, anchor, issue_epoch()?)
    }

    fn open_in_epoch(
        plan: CompiledPlan,
        anchor: StreamAnchor,
        epoch: StreamEpoch,
    ) -> Result<(Self, PreparedRenderer), CompileError> {
        // ADR-0047 clause 3's identity partition, from what admission copied into the plan.
        // A plan with no note-on producers gets an empty partition, which is right: nothing
        // can start a note, so nothing can name an occurrence.
        let minter = IdentityTable::from_admitted_plan(&plan)?;
        let plan = Arc::new(plan);
        Self::open_shared_with_minter(plan, anchor, epoch, minter)
    }

    fn open_shared_in_epoch(
        plan: Arc<CompiledPlan>,
        anchor: StreamAnchor,
        epoch: StreamEpoch,
    ) -> Result<(Self, PreparedRenderer), CompileError> {
        let minter = IdentityTable::from_admitted_plan(&plan)?;
        Self::open_shared_with_minter(plan, anchor, epoch, minter)
    }

    fn open_shared_with_minter(
        plan: Arc<CompiledPlan>,
        anchor: StreamAnchor,
        epoch: StreamEpoch,
        minter: IdentityTable,
    ) -> Result<(Self, PreparedRenderer), CompileError> {
        let id = minter.id();
        let renderer = PreparedRenderer::prepare(Arc::clone(&plan), anchor, epoch, id)?;
        let control = Self {
            epoch,
            plan,
            anchor,
            minter,
            outstanding: Vec::new(),
            in_force: ActivationSequence::INITIAL,
            last_issued: ActivationSequence::INITIAL,
            live_candidates: 0,
            live_notes_open: HeldNoteCount::NONE,
            ingress_store: None,
            has_scheduler: false,
        };
        Ok((control, renderer))
    }

    /// Only the opaque compiled-session replacement owns both returned halves.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn replace_compiled_shared(
        &self,
        plan: Arc<CompiledPlan>,
    ) -> Result<(Self, PreparedRenderer), CompileError> {
        Self::check_compiled_source(&plan)?;
        Self::open_shared_in_epoch(
            plan,
            StreamAnchor::new(SampleTime::ZERO, crate::time::PlanPosition::ZERO),
            self.epoch,
        )
    }

    /// Only an isolated compiled producer may retire its notes with a stopped owner.
    /// Any declared external range, adopted ingress or uncollected activation refuses;
    /// no live offer can enter the private session control during readmission.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn has_replacement_obligations(&self) -> bool {
        if self.live_candidates != 0
            || self.live_notes_open.get() != 0
            || self.ingress_store.is_some()
        {
            return true;
        }
        Self::has_external_note_ranges(&self.plan)
            || (self.plan.compiled_note_producer().is_none() && self.minter.live() != 0)
    }

    /// Plan-only part of reset admission, shared with pre-construction checks.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn has_external_note_ranges(plan: &CompiledPlan) -> bool {
        let compiled = plan
            .compiled_note_producer()
            .map(|producer| usize::from(producer.as_u16()));
        for (index, range) in plan.note_producer_ranges().iter().enumerate() {
            if range.get() != 0 && Some(index) != compiled {
                return true;
            }
        }
        false
    }

    /// This stream's epoch.
    pub const fn epoch(&self) -> StreamEpoch {
        self.epoch
    }

    pub(crate) const fn table_id(&self) -> crate::identity::TableId {
        self.minter.id()
    }

    /// The plan this stream renders.
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }

    /// Its identity, for a comparison that does not need the whole plan.
    pub fn plan_id(&self) -> PlanId {
        self.plan.id()
    }

    /// The activation sequence in force, which a replacement schedule must start from.
    ///
    /// A scheduler prepared after an activation was adopted inherits this rather than
    /// starting at `INITIAL`, because the control's next candidate supersedes it.
    pub const fn in_force(&self) -> ActivationSequence {
        self.in_force
    }

    /// The transport's current pairing of plan time and engine time.
    ///
    /// This is the value a schedule is placed at. The renderer holds the same pairing and
    /// reads it for `plan_position_of`; [`Self::open`] establishes both from one argument,
    /// and ADR-0050's activation is what moves them together afterwards.
    pub const fn anchor(&self) -> StreamAnchor {
        self.anchor
    }

    /// Build an activation that moves the transport to `request.position`.
    ///
    /// ADR-0050 clauses 3, 5 and 7, and everything that can refuse happens here rather than
    /// at the boundary. The candidate is stamped against a **working copy** of the minter,
    /// with the schedule in force releasing its outstanding occurrences into it first, so
    /// that the two schedules never compete for a producer's range and so that abandoning
    /// the candidate costs nothing — not an index, not a generation. The copy travels with
    /// the candidate and is promoted at [`Self::adopted`].
    ///
    /// **`stream` is the plan's whole admitted stream, not a suffix**, and that is what
    /// makes an ordinary seek correct rather than merely buildable. Two of clause 7's rules
    /// need what lies *before* the destination: a release whose note-on is before it has
    /// nothing to pair with and is omitted, and the notes open there are what bound the
    /// history against the producer's range. A suffix carries neither, so a builder handed
    /// one refuses every seek through a held note. The suffix is derived here instead, in one
    /// pass, off the audio thread.
    ///
    /// Nothing about the stream is touched on failure: the working copy is dropped and the
    /// authoritative table never saw a mint.
    pub fn plan_activation(
        &mut self,
        stream: &AdmittedCompiledStream,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        self.plan_activation_crossing(stream, request, crossing::CrossingMode::Expand)
    }
    pub(crate) fn plan_activation_for_loop(
        &mut self,
        stream: &AdmittedCompiledStream,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        self.plan_activation_crossing(stream, request, crossing::CrossingMode::Logical)
    }
    fn plan_activation_crossing(
        &mut self,
        stream: &AdmittedCompiledStream,
        request: ActivationRequest,
        mode: crossing::CrossingMode,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        self.plan_addressed_activation(stream.plan(), stream.events(), request, mode)
    }

    /// Build a seek candidate without losing exact note occurrence references.
    ///
    /// History, catch-up, offer, adoption and collection use the ordinary transport
    /// lifecycle. Notes already sounding at the destination are cut; only future
    /// note-ons are played. The complete admitted stream supplies the history.
    pub fn plan_exact_activation(
        &mut self,
        stream: &crate::schedule::exact::AdmittedExactCompiledStream,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        self.plan_addressed_activation(
            stream.plan(),
            stream.events(),
            request,
            crossing::CrossingMode::Expand,
        )
    }

    pub(crate) fn plan_exact_activation_for_loop(
        &mut self,
        stream: &crate::schedule::exact::AdmittedExactCompiledStream,
        request: ActivationRequest,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        self.plan_addressed_activation(
            stream.plan(),
            stream.events(),
            request,
            crossing::CrossingMode::Logical,
        )
    }

    fn plan_addressed_activation<E: crossing::ActivationInput>(
        &mut self,
        plan: PlanId,
        events: &[E],
        request: ActivationRequest,
        mode: crossing::CrossingMode,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        // **A candidate needs a schedule to be offered to, and one that does not exist yet
        // cannot be created afterwards**: preparing it stamps against the authoritative
        // minter, and an outstanding candidate is exactly what forbids that. Building here
        // would hand back a value whose only legal next step is withdrawal. An independent
        // review found the dead end.
        if !self.has_scheduler {
            return Err(ActivationBuildError::NoSchedule);
        }
        // ADR-0050 clause 8's scope, enforced rather than assumed. Two things go wrong
        // otherwise, and the second is why this refuses on the **store** rather than on the
        // notes it currently holds open. Clause 5's boundary mass release ends a live note
        // without passing through the store, stranding that note's release hold forever. And
        // ADR-0051 clause 6 leaves a gate reached by two producers with no ownership law, so
        // the catch-up's row can cut a live note the activation does not own.
        //
        // **A count of open notes cannot see either.** An offered note-on and its offered
        // release take that count back to zero while both are still queued and neither has
        // rendered — so an activation built there is built over a live note that is about to
        // sound, and its catch-up row can cut it. An independent review found exactly that
        // sequence. A stream that has adopted a store at all is out of scope, which is the
        // conservative reading and the only one the state supports.
        if let Some(store) = self.ingress_store {
            return Err(ActivationBuildError::LiveIngressAdopted { store });
        }
        if plan != self.plan.id() {
            return Err(ActivationBuildError::ForeignPlan {
                expected: self.plan.id(),
                actual: plan,
            });
        }
        // The effective point must exist before anything is stamped for it.
        if next_boundary(request.at).is_none() {
            return Err(ActivationBuildError::BoundaryUnrepresentable { at: request.at });
        }
        let sequence = self
            .last_issued
            .next()
            .ok_or(ActivationBuildError::SequenceExhausted)?;

        // The table as it will be **after** the activation: the schedule in force releases
        // its reservations, because clause 5's boundary release ends its notes.
        let quote = TransportActivationStorageQuote::for_mode(
            &self.plan,
            crate::schedule::ScheduleEventCount::new(events.len()),
            mode,
        )?;
        let mut minter = self.minter.working_copy()?;
        for identity in &self.outstanding {
            // **The resolution is checked rather than discarded.** This set is what the
            // control believes the schedule in force reserves, and releasing it is a state
            // reconstruction: an entry that does not name a live note means the belief is
            // wrong, and carrying on would either promote a leaked slot or surface later as
            // an over-emission that names the wrong cause. An independent review found the
            // result thrown away.
            //
            // **The refusal is unreachable, and here is the argument rather than a
            // reassurance.** Only `stamp_compiled` writes this set, and it appends exactly
            // what its own list left unpaired — indices it minted into the authoritative
            // table and did not release. Nothing else releases into that table: a candidate
            // is stamped against a *copy*, and promotion replaces the table and this set
            // together, from a copy in which every entry here had already been released. So
            // every recorded occurrence is live until the pair of them moves at once. It is
            // written as a refusal anyway because the alternative is discarding a
            // reconstruction result, which is the rule that brought it here. It has no test,
            // which is stated rather than covered by a fixture that cannot reach it.
            match minter.release(*identity) {
                crate::identity::Resolution::Live => {}
                resolution => {
                    return Err(ActivationBuildError::StaleReservation {
                        identity: *identity,
                        resolution,
                    });
                }
            }
        }

        // Placed against the requested time. Adoption may snap that forward, and clause 1
        // makes the whole stream shift with it rather than the plan position moving.
        let anchor = StreamAnchor::new(request.at, request.position);

        // One pass over the whole stream, and the anchor itself is what separates history
        // from suffix: `locate` already answers "is this before the destination?", so a
        // second comparison here would be a second authority on the same question.
        // Note-ons before the anchor retain their complete address. Keyed releases pair
        // newest-first by node and key (`SOUND-INV-025`); exact releases pair by their
        // reference. Neither walk may erase that distinction. Which side
        // that note-on is on is what decides whether the release belongs in the suffix at
        // all — and a table keyed by node alone would let a key opened after the anchor
        // absorb the release of one opened before it, which `stamp_into` then refuses as
        // unmatched. An independent review found the mismatch.
        // How many notes the history has open at once, against what the producer admits.
        // The history never reaches `stamp_into`, so without this a timeline the producer was
        // never entitled to emit would still decide which crossing releases the suffix omits —
        // and `plan_activation` would accept a stream that preparing refuses. An independent
        // review found the asymmetry.
        let admitted_notes = self
            .plan
            .compiled_note_producer()
            .and_then(|producer| {
                self.plan
                    .note_producer_ranges()
                    .get(producer.as_u16() as usize)
                    .copied()
            })
            .map_or(0, crate::quantities::HeldNoteCount::get);
        // ADR-0058 and `SOUND-INV-025` in one place: `OpenNotes` pairs by the complete
        // address and steals under the plan's policy when a
        // producer is full. Two books, because the boundary release ends every history note
        // at the anchor: the suffix begins with nothing sounding, so it must not see the
        // history's notes as held, while a release in the suffix must still learn that its
        // note-on lies before the anchor.
        let mut before_anchor = storage::book(&self.plan, events.len())?;
        let mut in_suffix = storage::book(&self.plan, events.len())?;
        let mut released_after_steal = 0_usize;
        let mut omitted_expressions = 0_usize;
        let mut placed = crate::schedule::storage::reserve(
            quote.input_events().get(),
            "activation source events",
        )?;
        // Where each placed event came from in the caller's admitted stream. The suffix drops
        // history and crossing-note releases, so a stamping error's index would otherwise name
        // a position in a list the caller has never seen — an independent review found it
        // reporting the fourth event of a stream as its first.
        let mut sources = crate::schedule::storage::reserve(
            quote.input_events().get(),
            "activation source events",
        )?;
        let mut omitted_releases = 0_usize;
        // ADR-0051. The last write before the destination, per prepared target. Note edges
        // write here too: a gate raised by automation and then dropped by a note-off before
        // the destination must be restored **low**, and a history that saw only
        // `SetParameter` would restore the raised value the note-off had undone.
        let mut values: Vec<Option<crate::quantities::ParameterValue>> = storage::filled(
            self.plan.parameter_targets().len(),
            None,
            "activation parameter history",
        )?;
        // Which prepared rows each note slot's gate is, resolved once by **physical**
        // `(node, control)` rather than by slot. Two prepared parameters aliasing one gate
        // would otherwise disagree — one forced low, a later one restoring what it read —
        // and whichever published last would win.
        let mut controllers = storage::filled(
            self.plan.parameter_targets().len(),
            None,
            "activation parameter history",
        )?;
        let gate_rows = gate_rows(&self.plan)?;
        // Note-ons still unpaired at the anchor, per note slot. Kept apart from
        // `before_anchor`, which the suffix decrements as it omits crossing releases: reusing
        // one counter for both erases the record that the note was open there, and the seek
        // then re-opens a gate nothing will lower.
        let mut open_at_anchor = storage::filled(
            self.plan.note_targets().len(),
            0_u32,
            "activation open depths",
        )?;

        for (event_index, event) in events.iter().copied().enumerate() {
            let time = match anchor.locate(event.position()) {
                Located::At(time) => time,
                Located::BeforeAnchor => {
                    // History. Only the note depth is read from it: what a locate restores
                    // to a parameter target is clause 7's catch-up batch, which this slice
                    // does not build.
                    match event.addressed() {
                        StampPayload::CrossingGate(_) => {
                            return Err(ActivationBuildError::CrossingGateLayout);
                        }
                        StampPayload::Controller(change) => {
                            if let Some(entry) =
                                controllers.get_mut(change.slot().parameter().index())
                            {
                                *entry = change.value();
                            }
                        }
                        StampPayload::SetParameter { slot, value } => {
                            if let Some(entry) = values.get_mut(slot.index()) {
                                *entry = Some(value);
                            }
                        }
                        // A bend in the history moves a note the boundary release ends; the
                        // catch-up restores the destination's override, never a note's own
                        // layer, so there is nothing of it to carry.
                        StampPayload::Expression {
                            note,
                            expression:
                                crate::controller::NoteExpression::Legato { key, velocity, .. },
                        } => {
                            if before_anchor
                                .find_at(event.position().as_u64(), note)
                                .is_some_and(|held| {
                                    event
                                        .position()
                                        .as_u64()
                                        .saturating_add(held.delay.as_u64())
                                        < anchor.position().as_u64()
                                })
                            {
                                write_magnitudes(&mut values, &self.plan, note.slot, key, velocity);
                            }
                        }
                        StampPayload::Bend { .. } | StampPayload::Expression { .. } => {}
                        StampPayload::NoteOn { note, velocity, .. } => {
                            let NoteAddress { slot, key, .. } = note;
                            require_note_producer(&self.plan, event_index)?;
                            write_gate(
                                &mut values,
                                &gate_rows,
                                slot,
                                crate::quantities::ParameterValue::ONE,
                            );
                            write_magnitudes(&mut values, &self.plan, slot, key, velocity);
                            if let Some(depth) = open_at_anchor.get_mut(slot.index()) {
                                *depth = depth.saturating_add(1);
                            }
                            match before_anchor
                                .open_for_plan_with::<crate::schedule::storage::Fixed>(
                                    event.position().as_u64(),
                                    note,
                                    (),
                                    Some(&self.plan),
                                )? {
                                crate::schedule::Opened::Admitted => {}
                                // The book's `Refused` is the minter's over-emission, which
                                // the history never reaches `stamp_into` to have reported —
                                // so it is reported here, with the minter's own cause.
                                crate::schedule::Opened::Refused => {
                                    return Err(ActivationBuildError::Stamp(
                                        SchedulePrepareError::Identity {
                                            event_index,
                                            source:
                                                crate::identity::IdentityError::ProducerOverEmitted {
                                                    producer: self
                                                        .plan
                                                        .compiled_note_producer()
                                                        .unwrap_or(ProducerId::new(0)),
                                                    admitted:
                                                        crate::quantities::HeldNoteCount::measured(
                                                            admitted_notes,
                                                        ),
                                                },
                                        },
                                    ));
                                }
                                // ADR-0058: the taken note ended before the anchor. Its gate
                                // row is lowered as its own release would have lowered it —
                                // unless the new note shares the node, whose gate stays up.
                                crate::schedule::Opened::Stole(victim) => {
                                    if victim.slot != slot {
                                        write_gate(
                                            &mut values,
                                            &gate_rows,
                                            victim.slot,
                                            crate::quantities::ParameterValue::ZERO,
                                        );
                                    }
                                    if let Some(depth) = open_at_anchor.get_mut(victim.slot.index())
                                    {
                                        *depth = depth.saturating_sub(1);
                                    }
                                }
                            }
                        }
                        StampPayload::NoteOff { note } => {
                            let slot = note.slot;
                            require_note_producer(&self.plan, event_index)?;
                            match before_anchor.close_at(event.position().as_u64(), note) {
                                crate::schedule::Closed::Paired(_) => {}
                                // ADR-0058 clause 5: the note was taken before this release
                                // arrived; nothing to lower, and the release is counted.
                                crate::schedule::Closed::DroppedAfterSteal(()) => {
                                    released_after_steal = released_after_steal.saturating_add(1);
                                    continue;
                                }
                                // Nothing to pair it with, on either side. `AdmittedCompiledStream`
                                // does not check pairing, and the suffix stamper never sees this
                                // event — so tolerating it here would turn a malformed timeline
                                // into a successful activation. Clause 5 omits a release whose
                                // note-on **precedes the anchor**, which this is not.
                                crate::schedule::Closed::Unmatched => {
                                    return Err(ActivationBuildError::Stamp(
                                        SchedulePrepareError::UnmatchedRelease { event_index },
                                    ));
                                }
                            }
                            write_gate(
                                &mut values,
                                &gate_rows,
                                slot,
                                crate::quantities::ParameterValue::ZERO,
                            );
                            if let Some(depth) = open_at_anchor.get_mut(slot.index()) {
                                *depth = depth.saturating_sub(1);
                            }
                        }
                    }
                    continue;
                }
                Located::Unrepresentable => {
                    return Err(ActivationBuildError::TimeUnrepresentable {
                        event_index,
                        position: event.position(),
                    });
                }
            };

            match event.addressed() {
                StampPayload::CrossingGate(_) => {
                    return Err(ActivationBuildError::CrossingGateLayout);
                }
                StampPayload::NoteOn { note, .. } => {
                    // The suffix's own steals are `stamp_into`'s to perform; the book here
                    // only has to agree with it about which notes are open, which it does by
                    // holding the same rule.
                    let _ = in_suffix.open_for_plan_with::<crate::schedule::storage::Fixed>(
                        event.position().as_u64(),
                        note,
                        (),
                        Some(&self.plan),
                    )?;
                }
                StampPayload::NoteOff { note } => {
                    let slot = note.slot;
                    // Paired in the suffix, or the release of a note the suffix's own steal
                    // took: either way `stamp_into` handles it, the latter by dropping and
                    // counting it.
                    let paired_here = !matches!(
                        in_suffix.close_at(event.position().as_u64(), note),
                        crate::schedule::Closed::Unmatched
                    );
                    // Asked once: a close that pairs removes the entry, so asking twice would
                    // read the second answer off an emptied book.
                    let crossing = if paired_here {
                        crate::schedule::Closed::Unmatched
                    } else {
                        before_anchor.close_at(event.position().as_u64(), note)
                    };
                    if let crate::schedule::Closed::DroppedAfterSteal(()) = crossing {
                        // ADR-0058 clause 5: its note was taken before the anchor. No note
                        // is sounding to end and no gate is owed — the taken voice's gate
                        // belongs to the note that took it — so the release is dropped and
                        // counted, not turned into a gate-down.
                        released_after_steal = released_after_steal.saturating_add(1);
                        continue;
                    } else if matches!(crossing, crate::schedule::Closed::Paired(_)) {
                        omitted_releases = omitted_releases.saturating_add(1);
                        // ADR-0051 clause 5: what is omitted is the note **contract**, not
                        // the gate write the plan authored. Dropping both leaves a gate that
                        // automation can raise after the destination with nothing left in the
                        // stream able to lower it — a note sounding that playing through
                        // would have ended. The identity goes; the gate write stays, at the
                        // release's own position.
                        let restore =
                            crate::render::ScopedParameterRestore::crossing_gate(&self.plan, slot)
                                .ok_or(ActivationBuildError::NoteGateNotPrepared {
                                    event_index,
                                    slot,
                                })?;
                        crate::schedule::storage::push(
                            &mut placed,
                            crossing::ActivationEvent::crossing(time, restore),
                            "activation placed events",
                        )?;
                        crate::schedule::storage::push(
                            &mut sources,
                            event_index,
                            "activation source indices",
                        )?;
                        continue;
                    }
                    // Neither side has a note-on for it. That is a malformed list rather
                    // than a seek, and stamping refuses it by name.
                }
                StampPayload::SetParameter { .. } | StampPayload::Controller(_) => {}
                // A bend of a note the suffix opened is stamped there; one whose note-on
                // precedes the anchor moves a note the boundary release ended, and is
                // omitted and counted, as its release would be.
                StampPayload::Bend { note, .. } | StampPayload::Expression { note, .. } => {
                    let now = event.position().as_u64();
                    if in_suffix.find_at(now, note).is_none()
                        && !in_suffix.taken_at(note)
                        && (before_anchor.find_at(now, note).is_some()
                            || before_anchor.taken_at(note))
                    {
                        omitted_expressions = omitted_expressions.saturating_add(1);
                        continue;
                    }
                }
            }
            crate::schedule::storage::push(
                &mut placed,
                crossing::ActivationEvent::addressed(time, event.addressed()),
                "activation placed events",
            )?;
            crate::schedule::storage::push(&mut sources, event_index, "activation source indices")?;
        }

        // ADR-0046 clause 4, and **against what repeats** — which is neither the stream this
        // candidate was derived from nor the suffix it carries. This is `admit_loop`'s first
        // caller: an interval reaches the offer candidate only through here, so "already
        // admitted" is a fact about the value rather than a rule someone has to remember.
        //
        // Judging the *suffix this candidate carries* misses events in
        // `[loop_start, request.position)`: the first pass skips them because it enters the
        // loop late, but every wrap after it re-anchors at the loop's start and plays them.
        // What repeats is a pass anchored at `loop_start`, so that is what is derived here.
        //
        // Judging the *original stream* would be harmless rather than wrong, and saying so is
        // the correction a merge review forced: `admit_loop` filters its input to the interval
        // before extending it, so history outside the loop cannot reach the window either way.
        // An earlier revision of this comment claimed that history was the discriminator, and
        // built a test on it that could not fail.
        //
        // **Two rules from two records, over one derived pass.** ADR-0046 clause 4 bounds the
        // pass's events per quantum against the compiled share; `SOUND-INV-017` bounds the
        // notes it holds at once against what the compiled producer is admitted for. Neither
        // implies the other. The second is the same rule the history walk above and
        // `stamp_into` below already apply to their own timelines; the pass a wrap replays is
        // a third, and it had no enforcement point — so a loop needing more identity than the
        // producer holds could be recorded here and would over-emit at its first real wrap.
        if let Some(interval) = request.loop_interval {
            let repeating = self.repeating_pass(events, interval)?;
            crate::admit::admit_loop(
                &repeating.positions,
                interval.start(),
                interval.end(),
                self.plan.compiled_event_share(),
            )
            .map_err(|source| ActivationBuildError::Loop {
                start: interval.start(),
                end: interval.end(),
                source,
            })?;
            // **Only where a producer exists to be measured against.** With none declared,
            // `admitted_notes` is zero and a pass holding any note would be refused as one
            // the producer admits nothing of — which is a different fact from there being no
            // producer at all, and it would classify one invalid note two ways depending on
            // whether a loop was supplied. That refusal has owners already:
            // `require_note_producer` above for a note in the history, and `stamp_into` below
            // for one in the suffix. An independent review found the misreport.
            if self.plan.compiled_note_producer().is_some() {
                crate::admit::admit_loop_polyphony(
                    repeating.peak,
                    crate::quantities::HeldNoteCount::measured(admitted_notes),
                    interval,
                )
                .map_err(|source| ActivationBuildError::Loop {
                    start: interval.start(),
                    end: interval.end(),
                    source,
                })?;
            }
        }

        // ADR-0051 clause 1. A gate held open by a note contract at the destination is owed
        // `ZERO`, whatever the last write before that position was. The boundary mass release
        // lowers it and the batch is published **after** those gate-downs, so a batch carrying
        // the raised value would re-raise it — and because a gate is edge-triggered, that pair
        // is a rising edge that restarts an envelope no note contract stands behind.
        //
        // **The predicate is the destination-open contract, not the mass release's scope.** A
        // forward seek can land inside a note the retired stream never sounded, and that gate
        // must still be low. The producer scope the clause also names holds structurally here
        // rather than as a branch: **no stream that can activate has a live ingress store**,
        // because `plan_activation` refuses once one is adopted and `latch_store` refuses
        // while a candidate is outstanding. So every contract this walk sees is the compiled
        // producer's. Phase 3's live ingress made those checks necessary rather than leaving
        // this as a fact about what the crate happened to contain. The store check is
        // intentionally not a count of notes currently open — that count goes to zero while
        // both edges of a live note are still queued.
        for (index, depth) in open_at_anchor.iter().copied().enumerate() {
            if depth == 0 {
                continue;
            }
            let Some(rows) = gate_rows.get(index) else {
                continue;
            };
            for row in rows {
                if let Some(entry) = values.get_mut(*row) {
                    *entry = Some(crate::quantities::ParameterValue::ZERO);
                }
            }
        }
        for address in self.plan.parameter_addresses() {
            let Some(target) = self.plan.parameter_targets().get(address.slot.index()) else {
                continue;
            };
            if target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                && (values
                    .get(address.slot.index())
                    .copied()
                    .flatten()
                    .unwrap_or(target.base)
                    != crate::quantities::ParameterValue::ZERO
                    || controllers
                        .get(address.slot.index())
                        .copied()
                        .flatten()
                        .is_some())
            {
                return Err(ActivationBuildError::NoteContextHistory { slot: address.slot });
            }
        }
        let catch_up = self.catch_up(request.at, &values, &controllers)?;

        let stamped = crate::schedule::commit(&mut minter, &self.plan, self.epoch, &placed)
            .map_err(|error| ActivationBuildError::Stamp(rebase(error, &sources)))?;
        let events = if mode == crossing::CrossingMode::Expand {
            crossing::expand(&self.plan, stamped.events)?
        } else {
            stamped.events
        };
        let outstanding = stamped.outstanding;
        let ended = storage::filled(self.index_space()?, None, "activation ended notes")?;
        let producers = self.note_producers()?;

        self.last_issued = sequence;
        self.live_candidates = self.live_candidates.saturating_add(1);
        Ok(Box::new(TransportActivation {
            epoch: self.epoch,
            sequence,
            supersedes: self.in_force,
            requested: request.at,
            position: request.position,
            events,
            outstanding,
            minter,
            omitted_releases,
            omitted_expressions,
            released_after_steal: released_after_steal.saturating_add(stamped.released_after_steal),
            expressions_after_steal: stamped.expressions_after_steal,
            catch_up,
            loop_interval: request.loop_interval,
            producers,
            ended,
            late: false,
            effective: None,
            retired: None,
        }))
    }

    /// Take a retired activation, promoting what it proves.
    ///
    /// Collection is the first moment adoption is a fact rather than a plan (ADR-0050
    /// clause 3): the renderer can end the epoch before the boundary — an oversized
    /// callback, a publication fault, a clock exhaustion — and then no later call advances
    /// toward it. Promoting at the offer would spend the candidate's generations for an
    /// activation that never happened.
    ///
    /// What is promoted is the candidate's own half of the value: its minter copy, its
    /// outstanding set and its sequence. The event list the box carries is the **retired**
    /// one, and it is freed here, off the audio thread, which is the whole reason the box
    /// travels back.
    ///
    /// **Refuses a value that is not this stream's**, and returns rather than ignoring it.
    /// The promotion installs an anchor, a minter and an outstanding set, so a retirement
    /// collected from another stream's scheduler would make this control mint from a table
    /// its own renderer treats as foreign — every note it then placed would be filtered as
    /// belonging to someone else. An independent review found that the first version checked
    /// only whether the value had been adopted at all.
    pub fn adopted(
        &mut self,
        retired: Box<TransportActivation>,
    ) -> Result<(), (Box<TransportActivation>, ActivationCollectError)> {
        // **The value goes back with the refusal**, exactly as a refused candidate does at
        // the offer, and for a stronger reason: a retirement is the only proof its own
        // control has that adoption happened. Consuming one handed to the wrong control
        // would leave the right one stuck on its previous sequence with every later
        // candidate refused as superseded, and nothing to re-derive it from. An independent
        // review found the first version unboxing before it checked.
        if retired.epoch != self.epoch {
            let error = ActivationCollectError::ForeignStream {
                candidate: retired.epoch,
                stream: self.epoch,
            };
            return Err((retired, error));
        }
        if retired.minter.id() != self.table_id() {
            let error = ActivationCollectError::ForeignTable {
                candidate: retired.minter.id(),
                stream: self.table_id(),
            };
            return Err((retired, error));
        }
        let Some(effective) = retired.effective else {
            return Err((retired, ActivationCollectError::NotAdopted));
        };
        if retired.sequence <= self.in_force {
            let error = ActivationCollectError::AlreadyPromoted {
                candidate: retired.sequence,
                in_force: self.in_force,
            };
            return Err((retired, error));
        }
        let retired = *retired;
        self.anchor = StreamAnchor::new(effective, retired.position);
        self.minter = retired.minter;
        self.outstanding = retired.outstanding;
        self.in_force = retired.sequence;
        self.live_candidates = self.live_candidates.saturating_sub(1);
        Ok(())
    }

    /// Discard an unadopted candidate, restoring nothing because nothing was taken.
    ///
    /// **Dropping a candidate instead of withdrawing it strands the control**, and the
    /// limitation is stated rather than defended: nothing decrements the outstanding count,
    /// so every later `stamp_compiled` refuses with `CandidateOutstanding`. An independent
    /// review asked for `Drop`-based bookkeeping; the value cannot reach its control from
    /// `Drop`, and the crate's real-time rules forbid the indirection that would let it. The
    /// exposure is small — after preparation there is no legitimate second stamping, because
    /// a stream has one schedule — and the refusal names itself, so a caller that hits it is
    /// told what happened rather than left with a silent stream. The next slice to touch
    /// this ownership should carry a token the type system can enforce.
    ///
    /// The whole of clause 3's withdrawal: the working copy the candidate carries is dropped
    /// with it and the authoritative table never saw the mints. A candidate returned refused
    /// at the offer comes back here.
    ///
    /// Takes the box the offer returned, and frees it **here**, off the audio thread, which
    /// is the whole reason it travels back at all. By box rather than by value so that a
    /// refusal can hand it back without moving three hundred bytes through a `Result`, which
    /// is the same shape [`Self::adopted`] uses for the same reason.
    pub fn withdraw(
        &mut self,
        activation: Box<TransportActivation>,
    ) -> Result<(), (Box<TransportActivation>, ActivationCollectError)> {
        // **Refuses what is not this control's to drop, and gives it back.** A foreign
        // candidate dropped here would free the owning control's snapshot while decrementing
        // a counter that is not its own, leaving that control unable to stamp for the rest of
        // the stream; a *retirement* dropped here would destroy the only proof its owner has
        // that adoption happened. An independent review found both, and they are the same
        // mistake `adopted` was already made to refuse.
        if activation.epoch != self.epoch {
            let error = ActivationCollectError::ForeignStream {
                candidate: activation.epoch,
                stream: self.epoch,
            };
            return Err((activation, error));
        }
        if activation.minter.id() != self.table_id() {
            let error = ActivationCollectError::ForeignTable {
                candidate: activation.minter.id(),
                stream: self.table_id(),
            };
            return Err((activation, error));
        }
        if activation.effective.is_some() {
            return Err((activation, ActivationCollectError::AlreadyAdopted));
        }
        drop(activation);
        self.live_candidates = self.live_candidates.saturating_sub(1);
        Ok(())
    }

    /// ADR-0051 clause 1's batch: one row per addressable parameter, at the requested time.
    ///
    /// A parameter with a write before the destination carries it; one with none carries the
    /// value it was **prepared** with — the target row's stored base, which is also the
    /// slot's — because a control survives an activation in node state and a skipped
    /// parameter would keep whatever the pre-seek position left. Either way the renderer
    /// takes the value as an **override-layer** write (`SOUND-INV-023`) and re-derives
    /// modulation from the slot, never from a flattened figure. Covering every address is
    /// also what makes the size exactly the address count — one row per writable control per
    /// node — which is the quantity the plan-dependent session-share admission checks: that
    /// count plus one for ADR-0050 clause 5's boundary mass release, and `first_refusal`
    /// acts on it.
    fn catch_up(
        &self,
        at: SampleTime,
        values: &[Option<crate::quantities::ParameterValue>],
        controllers: &[Option<crate::quantities::ParameterValue>],
    ) -> Result<Vec<crate::render::TimedEvent>, crate::schedule::ScheduleStorageError> {
        // One row per **addressable** parameter: a group's rows are its voice instances, and
        // the renderer fans the restored write out over them (`P06-S001`), so the batch is
        // the address count — the figure the catch-up share admits.
        let targets = self.plan.parameter_targets();
        let addresses = self.plan.parameter_addresses();
        let mut batch = crate::schedule::storage::reserve(addresses.len(), "activation catch-up")?;
        for address in addresses {
            let index = address.slot.index();
            let Some(target) = targets.get(index) else {
                continue;
            };
            let value = if matches!(
                self.plan.prepared_for_node(target.node),
                Some(crate::node::kernels::PreparedNode::NoteSource)
            ) {
                // An activation ends occurrences; their source state is not resumed.
                target.base
            } else {
                values.get(index).copied().flatten().unwrap_or(target.base)
            };
            crate::schedule::storage::push(
                &mut batch,
                crate::render::TimedEvent::new(
                    crate::render::EventEnvelope::new(
                        self.epoch,
                        at,
                        crate::time::TimeSource::Compiled,
                    ),
                    self.plan.resolve_controller(address.node).map_or(
                        crate::render::EventPayload::SetParameter {
                            slot: address.slot,
                            value,
                        },
                        |slot| {
                            crate::render::EventPayload::RestoreController(
                                crate::controller::ControllerRestore {
                                    slot,
                                    override_value: value,
                                    controller: controllers.get(index).copied().flatten(),
                                },
                            )
                        },
                    ),
                ),
                "activation catch-up",
            )?;
        }
        Ok(batch)
    }

    /// What a wrap replays: every event the loop interval contains, and how many notes it
    /// holds open at once.
    ///
    /// **One walk for both, because they are one pass.** The two quantities answer to
    /// different records — ADR-0046 clause 4 and `SOUND-INV-017` — but they are properties of
    /// the same events, and two walks over one interval is how they come to disagree about
    /// which events those are. The same reason `producer_spans` is one function, and here the
    /// disagreement would be silent: the density check would refuse against one set of
    /// positions while the polyphony check admitted against another.
    ///
    /// # Which events the positions carry
    ///
    /// Every event inside the interval, with **no note bookkeeping applied**, and that is
    /// ADR-0051's doing rather than an omission. An earlier shape tracked open depth so it
    /// could decide whether a release whose note-on lies before the interval carried an event
    /// at all — under the bare omission it did not. Clause 5 keeps that release's gate write
    /// at its own position, so **every** event inside the interval carries one and the
    /// question the bookkeeping answered no longer has two answers. Keeping the state would
    /// have been a check that cannot fail, and an independent review of the merge is what
    /// exposed the version that still skipped the position.
    ///
    /// # How the peak is counted
    ///
    /// The pass starts at **zero** open notes rather than inheriting the depth at
    /// `loop_start`. ADR-0050 clause 5's boundary mass release is what makes that true: a
    /// wrap ends the notes the previous pass opened, so the pass a wrap replays begins with
    /// nothing sounding. Inheriting a depth would count notes twice — once where they open
    /// and once in every later pass — and refuse loops that hold nothing.
    ///
    /// A release inside the interval closes its complete address: newest-first for a keyed
    /// edge, by reference for an exact edge. A release whose on edge lies **before**
    /// the interval is ADR-0051 clause 5's crossing release: it carries a bare gate-down and
    /// no note contract, so it lowers nothing here. Its own depth is spent, so a second
    /// release for that slot cannot claim to cross too.
    ///
    /// **A release that pairs with nothing on either side raises the peak rather than
    /// refusing.** Pairing has an owner — the anchored walk refuses one in history, and
    /// `stamp_into` refuses one in the suffix — and a second authority here is how the two
    /// come to disagree. Leaving it unpaired can only leave `live` higher than the truth, so
    /// a malformed stream is refused by this check or by its owner, never admitted by both.
    fn repeating_pass<E: crossing::ActivationInput>(
        &self,
        events: &[E],
        interval: LoopInterval,
    ) -> Result<RepeatingPass, ActivationBuildError> {
        let mut positions = crate::schedule::storage::reserve(
            events
                .len()
                .checked_mul(3)
                .ok_or(crate::schedule::ScheduleStorageError::Layout)?,
            "loop admission positions",
        )?;
        // Open on edges by complete address, on each side of the loop's start. Two tables rather
        // than one, because a release consults them in order and a shared counter could not
        // say which side the note it pairs with is on.
        // Two books, as the anchored walk keeps: the wrap's mass release ends every note the
        // previous pass opened, so the pass a wrap replays begins with nothing held — a note
        // opened before the loop is there only so a release inside it can be told apart from
        // an unmatched one, and never counts toward the producer's capacity. The outside
        // book therefore has no capacity to fill and never steals.
        let mut before = crate::schedule::storage::fixed_book(
            crate::schedule::ScheduleEventCount::new(events.len()),
            crate::quantities::HeldNoteCount::measured(u32::MAX),
            crate::ir::StealingPolicy::None,
        )?;
        let mut inside = storage::book(&self.plan, events.len())?;
        let mut live = 0_u32;
        let mut peak = 0_u32;
        for event in events.iter().copied() {
            let position = event.position();
            if position < interval.start() {
                match event.addressed() {
                    StampPayload::NoteOn { note, .. } => {
                        let _ = before.open_for_plan_with::<crate::schedule::storage::Fixed>(
                            position.as_u64(),
                            note,
                            (),
                            Some(&self.plan),
                        )?;
                    }
                    StampPayload::NoteOff { note } => {
                        let _ = before.close_at(position.as_u64(), note);
                    }
                    StampPayload::CrossingGate(_)
                    | StampPayload::Controller(_)
                    | StampPayload::SetParameter { .. }
                    | StampPayload::Bend { .. }
                    | StampPayload::Expression { .. } => {}
                }
                continue;
            }
            if position >= interval.end() {
                break;
            }
            match event.addressed() {
                StampPayload::NoteOn { note, .. } => {
                    let NoteAddress { slot, key, .. } = note;
                    crate::schedule::storage::push(
                        &mut positions,
                        position,
                        "loop admission positions",
                    )?;
                    match inside.open_for_plan_with::<crate::schedule::storage::Fixed>(
                        position.as_u64(),
                        note,
                        (),
                        Some(&self.plan),
                    )? {
                        // A steal ends one note as it starts another: the count is unmoved.
                        // Its **expansion** is charged where it lands (ADR-0058 clause 7): a
                        // retrigger is a release beside the note-on, and a fade-then-start
                        // is a reset and the note-on `fade` frames later, with the note's
                        // release displaced likewise. An independent read found only the
                        // authored position charged.
                        crate::schedule::Opened::Stole(victim) => {
                            match crate::schedule::OpenNotes::steal_shape(
                                self.plan.stealing_for(slot),
                                &victim,
                                slot,
                                key,
                            ) {
                                crate::schedule::StealShape::Retrigger => {
                                    crate::schedule::storage::push(
                                        &mut positions,
                                        position,
                                        "loop admission positions",
                                    )?
                                }
                                crate::schedule::StealShape::FadeThenStart(fade) => {
                                    if let Ok(starts) = position.checked_add(fade) {
                                        crate::schedule::storage::push(
                                            &mut positions,
                                            starts,
                                            "loop admission positions",
                                        )?;
                                        crate::schedule::storage::push(
                                            &mut positions,
                                            starts,
                                            "loop admission positions",
                                        )?;
                                    }
                                }
                            }
                        }
                        // Admitted, or refused — and a refused note-on still raises the peak
                        // rather than being dropped here: pairing and admission have owners,
                        // and a second authority is how the two come to disagree.
                        crate::schedule::Opened::Admitted | crate::schedule::Opened::Refused => {
                            live = live.saturating_add(1);
                            peak = peak.max(live);
                        }
                    }
                }
                StampPayload::NoteOff { note } => {
                    match inside.close_at(position.as_u64(), note) {
                        crate::schedule::Closed::Paired(note) => {
                            live = live.saturating_sub(1);
                            // Where the release lands, displaced with a delayed note.
                            if let Ok(ends) = position.checked_add(note.delay) {
                                crate::schedule::storage::push(
                                    &mut positions,
                                    ends,
                                    "loop admission positions",
                                )?;
                            }
                        }
                        crate::schedule::Closed::DroppedAfterSteal(()) => {}
                        crate::schedule::Closed::Unmatched => {
                            crate::schedule::storage::push(
                                &mut positions,
                                position,
                                "loop admission positions",
                            )?;
                            let _ = before.close_at(position.as_u64(), note);
                        }
                    }
                }
                StampPayload::CrossingGate(_)
                | StampPayload::Controller(_)
                | StampPayload::SetParameter { .. }
                | StampPayload::Bend { .. }
                | StampPayload::Expression { .. } => {
                    crate::schedule::storage::push(
                        &mut positions,
                        position,
                        "loop admission positions",
                    )?;
                }
            }
        }
        Ok(RepeatingPass {
            positions,
            peak: crate::quantities::HeldNoteCount::measured(peak),
        })
    }

    /// The producer whose schedule this activation replaces, which is the release's scope.
    ///
    /// **The compiled one, and only it.** ADR-0050 clause 5 ends the notes of "a producer
    /// whose schedule the activation replaces", and an activation replaces an
    /// `AdmittedCompiledStream` — nothing else. A scope that named every declared producer
    /// would, once a non-compiled one can sound a note, cut a performer's note on a seek: a
    /// seek moves plan time, it does not lift a finger. An independent review found the
    /// over-wide scope, and clause 8 already puts a non-compiled producer out of this
    /// record's reach.
    ///
    /// It is also what bounds the audio thread's walk. A plan may declare thousands of
    /// producers and still be admitted, because admission charges the identity **span**; an
    /// earlier revision walked the declarations and skipped the empty ones inside the loop,
    /// which left it `O(declarations)` while its comment claimed otherwise.
    fn note_producers(&self) -> Result<Vec<ProducerId>, crate::schedule::ScheduleStorageError> {
        let Some(compiled) = self.plan.compiled_note_producer() else {
            return Ok(Vec::new());
        };
        let admits = self
            .plan
            .note_producer_ranges()
            .get(compiled.as_u16() as usize)
            .copied()
            .is_some_and(|range| range.get() > 0);
        let mut producers =
            crate::schedule::storage::reserve(usize::from(admits), "activation producers")?;
        if admits {
            crate::schedule::storage::push(&mut producers, compiled, "activation producers")?;
        }
        Ok(producers)
    }

    /// How many identity indices the partition holds, which bounds one boundary release.
    fn index_space(&self) -> Result<usize, crate::schedule::ScheduleStorageError> {
        self.plan
            .note_producer_ranges()
            .iter()
            .try_fold(0usize, |total, range| {
                total
                    .checked_add(
                        usize::try_from(range.get())
                            .map_err(|_| crate::schedule::ScheduleStorageError::Layout)?,
                    )
                    .ok_or(crate::schedule::ScheduleStorageError::Layout)
            })
    }

    /// Whether this stream's one schedule has been prepared.
    pub const fn has_scheduler(&self) -> bool {
        self.has_scheduler
    }

    /// Record that this stream's schedule now exists.
    pub(crate) const fn scheduler_prepared(&mut self) {
        self.has_scheduler = true;
    }

    /// How many candidates are built and neither withdrawn nor collected.
    ///
    /// While any is, the authoritative minter may not move: each holds a snapshot that
    /// promotion installs, and a stamping committed in between would be rewound by it.
    pub const fn outstanding_candidates(&self) -> usize {
        self.live_candidates
    }

    /// The shared plan handle, for a caller that must keep it while the control is borrowed.
    pub(crate) const fn plan_arc(&self) -> &Arc<CompiledPlan> {
        &self.plan
    }

    /// Live notes this control has minted and not yet released.
    ///
    /// **A diagnostic, not a guard.** It counts note-ons this control has minted and not yet
    /// released, which goes to zero as soon as a release is *offered* — while both edges are
    /// still queued and neither has rendered. An earlier revision gated transport activation
    /// on it and an independent review found that sequence: the count says nothing about
    /// what is about to sound. `plan_activation` refuses on the adopted store instead.
    ///
    /// A `HeldNoteCount` because that is exactly what it is: notes a source holds open at
    /// once, the same quantity `SOUND-INV-017`'s admitted producer range bounds. A raw
    /// `usize` here would be comparable with a queue length and a frame count, which the
    /// critical newtype rule exists to prevent.
    pub const fn live_notes_open(&self) -> HeldNoteCount {
        self.live_notes_open
    }

    /// The authoritative minter: off-thread for compiled/live producers, or exclusively
    /// owned by ADR-0060's authored render path.
    ///
    /// Crate-private because a producer outside this crate has no admitted range: the
    /// partition is the plan's, and reaching it from elsewhere would put occurrences outside
    /// what admission checked.
    pub(crate) const fn minter_mut(&mut self) -> &mut IdentityTable {
        &mut self.minter
    }

    /// Record what a committed stamping left live in the allocator.
    ///
    /// Called by [`stamp_compiled`](crate::schedule::stamp_compiled), which is the only
    /// thing that commits against the authoritative table. Holding the set here rather than
    /// in the schedule is what lets a replacement be built while that schedule renders.
    ///
    /// **It accumulates**, because stamping does: every committed list mints into the one
    /// authoritative table and releases nothing, so a second stamping's set is additional
    /// rather than a replacement. Overwriting lost the first list's reservations while the
    /// minter still held them, and an activation could then not reclaim an index no schedule
    /// admitted to holding — an independent review found it. Promotion at collection is what
    /// resets the set, and it may, because the candidate was stamped against a copy with
    /// **all** of these already released.
    pub(crate) fn prepare_outstanding(
        &self,
        outstanding: &[NoteIdentity],
    ) -> Result<Vec<NoteIdentity>, crate::schedule::ScheduleStorageError> {
        let count = self
            .outstanding
            .len()
            .checked_add(outstanding.len())
            .ok_or(crate::schedule::ScheduleStorageError::Layout)?;
        let mut combined = crate::schedule::storage::reserve(count, "control outstanding notes")?;
        for note in self.outstanding.iter().chain(outstanding) {
            crate::schedule::storage::push(&mut combined, *note, "control outstanding notes")?;
        }
        Ok(combined)
    }
    pub(crate) fn install_outstanding(&mut self, outstanding: Vec<NoteIdentity>) {
        self.outstanding = outstanding;
    }
}

#[cfg(feature = "simulated-ingress")]
impl StreamControl {
    pub(crate) const fn continuation_sequence(&self) -> crate::transport::ActivationSequence {
        self.in_force
    }

    pub(crate) fn preflight_continuation_plan(
        &self,
        next: &CompiledPlan,
        bindings: &crate::plan::note_binding::NoteBindings,
    ) -> Result<(), crate::plan::ContinuationError> {
        if self.live_candidates != 0
            || self.ingress_store.is_some()
            || self.live_notes_open.get() != 0
            || bindings.old_plan() != self.plan.id()
            || bindings.new_plan() != next.id()
            || !self
                .minter
                .can_continue_plan(self.plan.id(), self.plan.note_targets().len())
        {
            return Err(crate::plan::ContinuationError::Storage);
        }
        if !self.minter.can_continue_notes(bindings) {
            // A structural global note destination stays fresh. An actual identity
            // naming it makes preservation unsupported, so the caller selects reset.
            return Err(crate::plan::ContinuationError::Plan);
        }
        Ok(())
    }

    /// Rebind the actual minter after the owning installation receipt, never a snapshot.
    pub(crate) fn collect_continuation_plan(
        &mut self,
        prepared: &mut Self,
        from: PlanId,
        to: PlanId,
        bindings: &crate::plan::note_binding::NoteBindings,
    ) -> Result<(), crate::plan::ContinuationError> {
        if self.plan.id() != from || prepared.plan.id() != to {
            return Err(crate::plan::ContinuationError::Storage);
        }
        self.preflight_continuation_plan(&prepared.plan, bindings)?;
        self.minter.continue_note_bindings(bindings);
        core::mem::swap(&mut self.plan, &mut prepared.plan);
        Ok(())
    }
}

#[cfg(test)]
mod group_tests;
