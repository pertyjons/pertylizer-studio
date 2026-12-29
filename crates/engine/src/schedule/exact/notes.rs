//! Whole-batch projected note edges, on the ordinary exact compiled lifecycle.
//! This note-only builder does not qualify native source context or voice intent.

use thiserror::Error;

use super::{
    AdmittedExactCompiledStream, ExactCompiledPayload, ExactCompiledStreamError, ExactNoteIssuer,
    ExactNoteReference, ExactPlanEvent, ExactReferenceError,
};
use crate::{
    articulation::{ArticulationError, NoteArticulation, PreparedVoiceArticulation},
    plan::{CompiledPlan, NoteSlot, PlanId},
    quantities::{HeldNoteCount, MidiNote, SampleRate, Velocity},
    schedule::{NoteAddress, OpenNotes, Opened, ScheduleEventCount, compiled_capacity},
    tempo::{
        MusicalTick,
        projection::{
            IntervalProjectionDisposition, PreparedIntervalProjection, ProjectionInputIndex,
            ProjectionWork,
        },
    },
    time::PlanPosition,
};

/// How this producer articulates overlapping intervals on one note target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Articulation {
    Polyphonic,
    Mono,
    Legato,
    Unison,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ExactNoteTarget {
    slot: NoteSlot,
    key: MidiNote,
    velocity: Velocity,
    articulation: Articulation,
    articulation_intent: NoteArticulation,
    prepared_articulation: PreparedVoiceArticulation,
}
impl ExactNoteTarget {
    pub const fn new(slot: NoteSlot, key: MidiNote, velocity: Velocity) -> Self {
        Self {
            slot,
            key,
            velocity,
            articulation: Articulation::Polyphonic,
            articulation_intent: NoteArticulation::NONE,
            prepared_articulation: PreparedVoiceArticulation::NONE,
        }
    }
    /// Attach validated per-note legato, glide, and vibrato intent.
    pub const fn with_articulation(mut self, articulation: NoteArticulation) -> Self {
        self.articulation_intent = articulation;
        self
    }
    pub const fn slot(self) -> NoteSlot {
        self.slot
    }
    pub const fn key(self) -> MidiNote {
        self.key
    }
    pub const fn velocity(self) -> Velocity {
        self.velocity
    }
    pub const fn articulation_intent(self) -> NoteArticulation {
        self.articulation_intent
    }
}

#[path = "notes_storage.rs"]
mod storage;
use crate::schedule::{ScheduleStorageError, storage as arrays};
pub use storage::ProjectedNoteStorageQuote;

/// Read the identity from the source itself, never from a second copied header.
/// Keys must be stable, with lawful full-identity ordering during preparation.
/// Methods run off-thread; target() is snapshotted once per input.
/// Ordering traversal/count is private. Targets must not derive identity from it.
/// Callback/comparator allocation and side effects are the caller's responsibility.
pub trait ProjectedNoteIntent {
    /// Include capacity for held-note fallback in the pre-projection quote.
    const ADMITS_MONOPHONIC: bool = false;
    type LogicalKey: Ord + ?Sized;
    fn logical_key(&self) -> &Self::LogicalKey;
    fn target(&self) -> Option<ExactNoteTarget>;
}

/// Finite list capacity, distinct from a per-quantum event share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ExactNoteEventCount(usize);
impl ExactNoteEventCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Bookkeeping includes recorded projection work. It is not a total compiler
/// CPU/latency budget or the existing admission walk's cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ExactNoteBuildLimits {
    pub events: ExactNoteEventCount,
    pub work: ProjectionWork,
}

/// Source origin of one event in an admitted exact compiled stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum ExactEventOrigin {
    /// Event emitted from a projected note interval input at this index.
    Note(ProjectionInputIndex),
    /// Event emitted from the merged control slice at this index.
    Control(usize),
}
impl ExactEventOrigin {
    /// Projected note input index when this event came from a note interval.
    #[must_use]
    pub const fn note_input(self) -> Option<ProjectionInputIndex> {
        match self {
            Self::Note(index) => Some(index),
            Self::Control(_) => None,
        }
    }
}

/// Retains the same map and source payloads alongside the admitted exact stream.
/// The stream is finite; seek/loop/mixed support remains the exact API's scope.
#[derive(Debug)]
#[must_use]
pub struct AdmittedProjectedNotes<T> {
    projection: PreparedIntervalProjection<T>,
    references: Vec<Option<ExactNoteReference>>,
    event_inputs: Vec<ExactEventOrigin>,
    stream: AdmittedExactCompiledStream,
    work: ProjectionWork,
}
impl<T> AdmittedProjectedNotes<T> {
    pub const fn projection(&self) -> &PreparedIntervalProjection<T> {
        &self.projection
    }
    /// Aligned with projection dispositions; non-emitting inputs have None.
    pub fn references(&self) -> &[Option<ExactNoteReference>] {
        &self.references
    }
    /// Aligned with the sorted admitted event list, for source diagnostics.
    pub fn event_inputs(&self) -> &[ExactEventOrigin] {
        &self.event_inputs
    }
    pub const fn stream(&self) -> &AdmittedExactCompiledStream {
        &self.stream
    }
    /// New retained arrays only; projection/map/payload owners remain inherited.
    pub fn additional_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, ScheduleStorageError> {
        arrays::add(
            arrays::add(
                arrays::bytes::<Option<ExactNoteReference>>(self.references.capacity())?,
                arrays::bytes::<ExactEventOrigin>(self.event_inputs.capacity())?,
            )?,
            self.stream.retained_backing_bytes()?,
        )
    }
    pub const fn work(&self) -> ProjectionWork {
        self.work
    }
}

#[derive(Debug, Error)]
#[error("exact note admission failed: {cause}")]
pub struct ExactNoteAdmissionFailure {
    #[source]
    cause: ExactCompiledStreamError,
    event_inputs: Vec<ExactEventOrigin>,
}
impl ExactNoteAdmissionFailure {
    pub const fn cause(&self) -> &ExactCompiledStreamError {
        &self.cause
    }
    pub fn event_inputs(&self) -> &[ExactEventOrigin] {
        &self.event_inputs
    }
}

#[derive(Debug, Error)]
pub enum ExactNoteBuildError {
    #[error("projected tempo map differs from the synchronized delay clock")]
    PlanTempoMismatch,
    #[error(transparent)]
    Storage(#[from] ScheduleStorageError),
    #[error("projection rate {projected:?} differs from plan rate {planned:?}")]
    SampleRate {
        projected: SampleRate,
        planned: SampleRate,
    },
    #[error("logical key at input {duplicate:?} repeats input {first:?}")]
    Duplicate {
        first: ProjectionInputIndex,
        duplicate: ProjectionInputIndex,
    },
    #[error("positive frame input {input:?} has no note target")]
    MissingTarget { input: ProjectionInputIndex },
    #[error("input {input:?} targets {actual}, expected {expected}")]
    ForeignTarget {
        input: ProjectionInputIndex,
        expected: PlanId,
        actual: PlanId,
    },
    #[error("exact note event count overflows")]
    EventCountOverflow,
    #[error("exact notes need {required:?} events, capacity is {capacity:?}")]
    Events {
        required: ExactNoteEventCount,
        capacity: ExactNoteEventCount,
    },
    #[error("exact note preparation exceeds work capacity {capacity:?}")]
    Work { capacity: ProjectionWork },
    #[error("exact note reference allocation failed: {0}")]
    Reference(#[from] ExactReferenceError),
    #[error(transparent)]
    Admission(#[from] ExactNoteAdmissionFailure),
    #[error("input {input:?} requests monophonic priority without declaring construction capacity")]
    UnquotedMono { input: ProjectionInputIndex },
    #[error("inconsistent prepared note input {input:?}")]
    InconsistentInput { input: ProjectionInputIndex },
    #[error("invalid per-note articulation at input {input:?}: {source}")]
    Articulation {
        input: ProjectionInputIndex,
        #[source]
        source: ArticulationError,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HeldPhrase {
    input: ProjectionInputIndex,
    anchor: ProjectionInputIndex,
    start_tick: MusicalTick,
    end_tick: MusicalTick,
    rank: usize,
    claimed_at_pos: bool,
    stolen: bool,
}

fn slot_tuning(plan: &CompiledPlan, slot: NoteSlot) -> Option<&crate::tuning::PreparedTuning> {
    plan.note_magnitudes_of(slot).iter().find_map(|magnitude| {
        if magnitude.magnitude == crate::node::NoteMagnitude::Pitch {
            magnitude
                .tuning
                .and_then(|tuning| plan.prepared_tunings().get(tuning.index()))
        } else {
            None
        }
    })
}

fn musical_span<T>(
    dispositions: &[IntervalProjectionDisposition<T>],
    input: ProjectionInputIndex,
) -> Option<(MusicalTick, MusicalTick)> {
    match dispositions.get(input.get())? {
        IntervalProjectionDisposition::Interval(note) => Some((
            note.musical_interval().start(),
            note.musical_interval().end(),
        )),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeKind {
    Release,
    Start,
    Repitch(ProjectionInputIndex),
    PhraseEnd(ProjectionInputIndex),
}
struct Edge {
    position: PlanPosition,
    tick: MusicalTick,
    kind: EdgeKind,
    input: ProjectionInputIndex,
}

fn intent<T>(disposition: &IntervalProjectionDisposition<T>) -> &T {
    match disposition {
        IntervalProjectionDisposition::Interval(note) => note.payload(),
        IntervalProjectionDisposition::Collapsed(note) => note.payload(),
        IntervalProjectionDisposition::Omitted(note) => note,
    }
}

/// Admit one note-only compiled producer. Equal-kind frame ties use musical
/// time, then the caller's explicit (and potentially audible) input tie order.
/// Release-first can remove sub-frame overlap; no Phase 9 ordering is changed.
pub fn admit_projected_notes<T: ProjectedNoteIntent>(
    plan: &CompiledPlan,
    projection: PreparedIntervalProjection<T>,
    limits: ExactNoteBuildLimits,
) -> Result<AdmittedProjectedNotes<T>, ExactNoteBuildError> {
    admit_projected_notes_with_controls(plan, projection, limits, &[])
}

/// Admit projected note intervals interleaved with sorted parameter/control events.
///
/// Control events at the same `PlanPosition` as note edges are ordered before the
/// note edges so parameter changes at tick `t` take effect on notes starting at `t`.
pub fn admit_projected_notes_with_controls<T: ProjectedNoteIntent>(
    plan: &CompiledPlan,
    projection: PreparedIntervalProjection<T>,
    limits: ExactNoteBuildLimits,
    controls: &[ExactPlanEvent],
) -> Result<AdmittedProjectedNotes<T>, ExactNoteBuildError> {
    if projection.sample_rate().as_f32().to_bits() != plan.sample_rate().as_f32().to_bits() {
        return Err(ExactNoteBuildError::SampleRate {
            projected: projection.sample_rate(),
            planned: plan.sample_rate(),
        });
    }
    if !plan.accepts_transport(projection.tempo_map()) {
        return Err(ExactNoteBuildError::PlanTempoMismatch);
    }
    let dispositions = projection.dispositions();
    let positive = dispositions
        .iter()
        .filter(|d| matches!(d, IntervalProjectionDisposition::Interval(_)))
        .count();
    let count = positive
        .checked_mul(2)
        .ok_or(ExactNoteBuildError::EventCountOverflow)?;
    if !T::ADMITS_MONOPHONIC && count > limits.events.get() {
        return Err(ExactNoteBuildError::Events {
            required: ExactNoteEventCount::new(count),
            capacity: limits.events,
        });
    }
    let work = dispositions
        .len()
        .checked_mul(2)
        .and_then(|n| n.checked_add(positive))
        .and_then(|n| count.checked_mul(2).and_then(|edges| n.checked_add(edges)))
        .and_then(|n| n.checked_add(projection.work().get()))
        .filter(|n| *n <= limits.work.get())
        .map(ProjectionWork::new)
        .ok_or(ExactNoteBuildError::Work {
            capacity: limits.work,
        })?;
    let _quote = ProjectedNoteStorageQuote::for_projection(plan, &projection)?;
    let mut targets = arrays::reserve(dispositions.len(), "projected targets")?;
    let mut logical_rank: Vec<usize> = Vec::new();
    let mut needs_phrase_expansion = false;
    let mut has_poly_legato = false;
    {
        let mut keys: Vec<(&T::LogicalKey, ProjectionInputIndex)> =
            arrays::reserve(dispositions.len(), "projected logical keys")?;
        for (index, disposition) in dispositions.iter().enumerate() {
            let input = ProjectionInputIndex::new(index);
            let source = intent(disposition);
            let key = source.logical_key();
            match keys.binary_search_by(|(stored, _)| (*stored).cmp(key)) {
                Ok(position) => {
                    let (_, first) = keys
                        .get(position)
                        .ok_or(ScheduleStorageError::Capacity("projected key lookup"))?;
                    return Err(ExactNoteBuildError::Duplicate {
                        first: *first,
                        duplicate: input,
                    });
                }
                Err(position) => super::storage::insert(
                    &mut keys,
                    position,
                    (key, input),
                    "projected logical keys",
                )?,
            }
            let mut target = source.target();
            if let Some(target) = &mut target {
                if target.slot.plan() != plan.id() {
                    return Err(ExactNoteBuildError::ForeignTarget {
                        input,
                        expected: plan.id(),
                        actual: target.slot.plan(),
                    });
                }
                target.articulation = plan
                    .note_targets()
                    .get(target.slot.index())
                    .ok_or(ExactNoteBuildError::InconsistentInput { input })?
                    .articulation;
                let tuning = slot_tuning(plan, target.slot);
                target.prepared_articulation = PreparedVoiceArticulation::prepare(
                    target.articulation_intent,
                    target.key,
                    tuning,
                    plan.sample_rate(),
                )
                .map_err(|source| ExactNoteBuildError::Articulation { input, source })?;
                let wants_phrase = target.articulation != Articulation::Polyphonic
                    || target.articulation_intent.legato;
                if wants_phrase && !T::ADMITS_MONOPHONIC {
                    return Err(ExactNoteBuildError::UnquotedMono { input });
                }
                if wants_phrase {
                    needs_phrase_expansion = true;
                }
                if target.articulation == Articulation::Polyphonic
                    && target.articulation_intent.legato
                {
                    has_poly_legato = true;
                }
            } else if matches!(disposition, IntervalProjectionDisposition::Interval(_)) {
                return Err(ExactNoteBuildError::MissingTarget { input });
            }
            arrays::push(&mut targets, target, "projected targets")?;
        }
        if needs_phrase_expansion {
            logical_rank = arrays::filled(dispositions.len(), 0, "projected logical ranks")?;
            for (rank, &(_, input)) in keys.iter().enumerate() {
                logical_rank[input.get()] = rank;
            }
        }
    }
    let mut edges = arrays::reserve(count, "projected edges")?;
    let mut references = arrays::reserve(dispositions.len(), "projected references")?;
    let mut issuer = ExactNoteIssuer::new()?;
    for (index, disposition) in dispositions.iter().enumerate() {
        if let IntervalProjectionDisposition::Interval(note) = disposition {
            let input = ProjectionInputIndex::new(index);
            arrays::push(
                &mut references,
                Some(issuer.issue()?),
                "projected references",
            )?;
            arrays::push(
                &mut edges,
                Edge {
                    position: note.start(),
                    tick: note.musical_interval().start(),
                    kind: EdgeKind::Start,
                    input,
                },
                "projected edges",
            )?;
            arrays::push(
                &mut edges,
                Edge {
                    position: note.end(),
                    tick: note.musical_interval().end(),
                    kind: EdgeKind::Release,
                    input,
                },
                "projected edges",
            )?;
        } else {
            arrays::push(&mut references, None, "projected references")?;
        }
    }
    // The input position makes this a total key; stability of the sort is not
    // an implicit policy. References never participate in ordering or seeds.
    edges.sort_unstable_by_key(|edge| {
        (
            edge.position,
            matches!(edge.kind, EdgeKind::Start),
            edge.tick,
            edge.input.get(),
        )
    });
    let mono = needs_phrase_expansion;
    let mut work = work;
    // At most an off and an on per authored edge. Count the actual output
    // before reserving so an event limit equal to the exact count succeeds.
    let mut expanded = if mono {
        arrays::reserve(
            count
                .checked_mul(2)
                .ok_or(ExactNoteBuildError::EventCountOverflow)?,
            "mono transitions",
        )?
    } else {
        Vec::new()
    };
    if mono {
        let mut held: Vec<HeldPhrase> = arrays::reserve(positive, "mono held notes")?;
        let mut retired = arrays::filled(dispositions.len(), false, "retired legato predecessors")?;
        let mut consumed = arrays::filled(edges.len(), false, "consumed batch edges")?;
        let mut steal_book: Option<OpenNotes<ProjectionInputIndex>> =
            if has_poly_legato && plan.stealing().steals() {
                let (_, cap) = compiled_capacity(plan);
                Some(arrays::fixed_book_for(
                    ScheduleEventCount::new(count),
                    HeldNoteCount::measured(cap),
                    plan.stealing(),
                )?)
            } else {
                None
            };

        let mut batch_start = 0usize;
        while batch_start < edges.len() {
            let pos = edges[batch_start].position;
            let mut batch_end = batch_start + 1;
            while batch_end < edges.len() && edges[batch_end].position == pos {
                batch_end += 1;
            }
            let mut starts_begin = batch_start;
            while starts_begin < batch_end && matches!(edges[starts_begin].kind, EdgeKind::Release)
            {
                starts_begin += 1;
            }

            let charge_work =
                |work: &mut ProjectionWork, held_len: usize| -> Result<(), ExactNoteBuildError> {
                    let visits = held_len
                        .checked_mul(4)
                        .and_then(|n| n.checked_add(1))
                        .and_then(|n| n.checked_add(work.get()))
                        .filter(|n| *n <= limits.work.get())
                        .ok_or(ExactNoteBuildError::Work {
                            capacity: limits.work,
                        })?;
                    *work = ProjectionWork::new(visits);
                    Ok(())
                };

            let emit_release = |edge: &Edge,
                                retired: &[bool],
                                held: &mut Vec<HeldPhrase>,
                                expanded: &mut Vec<Edge>,
                                steal_book: &mut Option<OpenNotes<ProjectionInputIndex>>|
             -> Result<(), ExactNoteBuildError> {
                let input = edge.input;
                if retired[input.get()] {
                    return Ok(());
                }
                let target =
                    targets[input.get()].ok_or(ExactNoteBuildError::InconsistentInput { input })?;
                let Some(index) = held.iter().position(|old| old.input == input) else {
                    if target.articulation == Articulation::Unison {
                        return Ok(());
                    }
                    return Err(ExactNoteBuildError::InconsistentInput { input });
                };
                let latest_before = held.iter().rposition(|entry| {
                    targets[entry.input.get()]
                        .is_some_and(|other| plan.same_phrase_scope(other.slot, target.slot))
                });
                let entry = held.remove(index);
                if target.articulation == Articulation::Polyphonic {
                    arrays::push(
                        expanded,
                        Edge {
                            position: edge.position,
                            tick: edge.tick,
                            kind: EdgeKind::PhraseEnd(entry.anchor),
                            input,
                        },
                        "mono transitions",
                    )?;
                    if let Some(book) = steal_book.as_mut()
                        && let Some(root) = targets[entry.anchor.get()]
                        && let Some(reference) = references[entry.anchor.get()]
                    {
                        let _ = book.close_at(
                            edge.position.as_u64(),
                            NoteAddress {
                                slot: root.slot,
                                key: root.key,
                                reference: Some(reference),
                            },
                        );
                    }
                    return Ok(());
                }
                if latest_before == Some(index) {
                    let resumed_idx = held.iter().rposition(|other| {
                        targets[other.input.get()]
                            .is_some_and(|t| plan.same_phrase_scope(t.slot, target.slot))
                    });
                    if target.articulation == Articulation::Legato {
                        if let Some(r_idx) = resumed_idx {
                            let resumed_input = held[r_idx].input;
                            arrays::push(
                                expanded,
                                Edge {
                                    position: edge.position,
                                    tick: edge.tick,
                                    kind: EdgeKind::Repitch(entry.anchor),
                                    input: resumed_input,
                                },
                                "mono transitions",
                            )?;
                        } else {
                            arrays::push(
                                expanded,
                                Edge {
                                    position: edge.position,
                                    tick: edge.tick,
                                    kind: EdgeKind::PhraseEnd(entry.anchor),
                                    input,
                                },
                                "mono transitions",
                            )?;
                        }
                    } else if target.articulation == Articulation::Mono {
                        arrays::push(
                            expanded,
                            Edge {
                                position: edge.position,
                                tick: edge.tick,
                                kind: EdgeKind::PhraseEnd(entry.anchor),
                                input,
                            },
                            "mono transitions",
                        )?;
                        if let Some(r_idx) = resumed_idx {
                            let resumed_input = held[r_idx].input;
                            held[r_idx].anchor = resumed_input;
                            arrays::push(
                                expanded,
                                Edge {
                                    position: edge.position,
                                    tick: edge.tick,
                                    kind: EdgeKind::Start,
                                    input: resumed_input,
                                },
                                "mono transitions",
                            )?;
                        }
                    } else {
                        arrays::push(
                            expanded,
                            Edge {
                                position: edge.position,
                                tick: edge.tick,
                                kind: EdgeKind::PhraseEnd(entry.anchor),
                                input,
                            },
                            "mono transitions",
                        )?;
                    }
                }
                Ok(())
            };

            // Sub-phase 1: Match incoming per-note legato starts against eligible live or
            // abutting predecessors in deterministic `(tick, key, logical_rank)` order
            // without reordering ordinary simultaneous starts or releases. Any emitted
            // repitches are rotated behind unclaimed releases emitted in Sub-phase 2 so
            // all releases at `pos` precede repitches and keep their exact input tie order.
            let expanded_batch_start = expanded.len();
            let mut last_legato_order: Option<(MusicalTick, u8, usize)> = None;
            loop {
                let mut next_pick: Option<(usize, (MusicalTick, u8, usize))> = None;
                for s_idx in starts_begin..batch_end {
                    let s_edge = &edges[s_idx];
                    let Some(target) = targets[s_edge.input.get()] else {
                        continue;
                    };
                    if !target.articulation_intent.legato {
                        continue;
                    }
                    let order = (
                        s_edge.tick,
                        target.key.as_u8(),
                        logical_rank[s_edge.input.get()],
                    );
                    if last_legato_order.is_some_and(|prev| order <= prev) {
                        continue;
                    }
                    if next_pick.is_none_or(|(_, best_order)| order < best_order) {
                        next_pick = Some((s_idx, order));
                    }
                }
                let Some((s_idx, order)) = next_pick else {
                    break;
                };
                last_legato_order = Some(order);
                let s_edge = &edges[s_idx];
                let input = s_edge.input;
                let target =
                    targets[input.get()].ok_or(ExactNoteBuildError::InconsistentInput { input })?;
                let Some((succ_start_tick, succ_end_tick)) = musical_span(dispositions, input)
                else {
                    return Err(ExactNoteBuildError::InconsistentInput { input });
                };
                charge_work(&mut work, held.len())?;

                if target.articulation == Articulation::Polyphonic {
                    let mut best: Option<(usize, u8, std::cmp::Reverse<MusicalTick>, usize)> = None;
                    for (h_idx, candidate) in held.iter().enumerate() {
                        if candidate.claimed_at_pos
                            || candidate.stolen
                            || candidate.start_tick >= succ_start_tick
                            || candidate.end_tick < succ_start_tick
                        {
                            continue;
                        }
                        let Some(cand_target) = targets[candidate.input.get()] else {
                            continue;
                        };
                        // A note never continues one from another track of the instrument.
                        if cand_target.slot != target.slot
                            || cand_target.articulation_intent.lane
                                != target.articulation_intent.lane
                        {
                            continue;
                        }
                        if let Some(book) = steal_book.as_mut()
                            && let Some(root) = targets[candidate.anchor.get()]
                            && let Some(reference) = references[candidate.anchor.get()]
                            && book
                                .find_at(
                                    pos.as_u64(),
                                    NoteAddress {
                                        slot: root.slot,
                                        key: root.key,
                                        reference: Some(reference),
                                    },
                                )
                                .is_none()
                        {
                            continue;
                        }
                        let dist = cand_target.key.as_u8().abs_diff(target.key.as_u8());
                        let key = (
                            dist,
                            std::cmp::Reverse(candidate.start_tick),
                            candidate.rank,
                        );
                        if best.is_none_or(|(_, bd, bs, br)| key < (bd, bs, br)) {
                            best = Some((
                                h_idx,
                                dist,
                                std::cmp::Reverse(candidate.start_tick),
                                candidate.rank,
                            ));
                        }
                    }
                    if let Some((pred_idx, ..)) = best {
                        consumed[s_idx] = true;
                        let pred = held[pred_idx];
                        if let Some(r_idx) = (batch_start..starts_begin)
                            .find(|&i| !consumed[i] && edges[i].input == pred.input)
                        {
                            consumed[r_idx] = true;
                        } else {
                            retired[pred.input.get()] = true;
                        }
                        held[pred_idx] = HeldPhrase {
                            input,
                            anchor: pred.anchor,
                            start_tick: succ_start_tick,
                            end_tick: succ_end_tick,
                            rank: logical_rank[input.get()],
                            claimed_at_pos: true,
                            stolen: false,
                        };
                        arrays::push(
                            &mut expanded,
                            Edge {
                                position: s_edge.position,
                                tick: s_edge.tick,
                                kind: EdgeKind::Repitch(pred.anchor),
                                input,
                            },
                            "mono transitions",
                        )?;
                    }
                } else {
                    // Only the latest held entry in a Mono/Legato/Unison phrase is actively
                    // sounding; never skip past a newly claimed successor onto an inactive
                    // fallback note whose occurrence has already ended.
                    let latest_idx = held.iter().rposition(|candidate| {
                        targets[candidate.input.get()]
                            .is_some_and(|other| plan.same_phrase_scope(other.slot, target.slot))
                    });
                    if let Some(prev_idx) = latest_idx
                        && !held[prev_idx].claimed_at_pos
                        && !held[prev_idx].stolen
                        && held[prev_idx].start_tick < succ_start_tick
                        && held[prev_idx].end_tick >= succ_start_tick
                    {
                        consumed[s_idx] = true;
                        let prev = held[prev_idx];
                        if let Some(r_idx) = (batch_start..starts_begin)
                            .find(|&i| !consumed[i] && edges[i].input == prev.input)
                        {
                            consumed[r_idx] = true;
                            held.remove(prev_idx);
                        } else if target.articulation == Articulation::Unison {
                            held.remove(prev_idx);
                            retired[prev.input.get()] = true;
                        }
                        arrays::push(
                            &mut held,
                            HeldPhrase {
                                input,
                                anchor: prev.anchor,
                                start_tick: succ_start_tick,
                                end_tick: succ_end_tick,
                                rank: logical_rank[input.get()],
                                claimed_at_pos: true,
                                stolen: false,
                            },
                            "mono held notes",
                        )?;
                        arrays::push(
                            &mut expanded,
                            Edge {
                                position: s_edge.position,
                                tick: s_edge.tick,
                                kind: EdgeKind::Repitch(prev.anchor),
                                input,
                            },
                            "mono transitions",
                        )?;
                    }
                }
            }
            let repitch_end = expanded.len();

            // Sub-phase 2: Emit all unclaimed releases at `pos` in exact original input tie
            // order, then rotate them ahead of Sub-phase 1's repitches (disjoint scopes/voices).
            for r_idx in batch_start..starts_begin {
                if consumed[r_idx] {
                    continue;
                }
                charge_work(&mut work, held.len())?;
                consumed[r_idx] = true;
                emit_release(
                    &edges[r_idx],
                    &retired,
                    &mut held,
                    &mut expanded,
                    &mut steal_book,
                )?;
            }
            if repitch_end > expanded_batch_start && expanded.len() > repitch_end {
                expanded[expanded_batch_start..].rotate_left(repitch_end - expanded_batch_start);
            }

            // Sub-phase 3: Process all remaining ordinary starts (and unmatched legato starts).
            for s_idx in starts_begin..batch_end {
                if consumed[s_idx] {
                    continue;
                }
                let s_edge = &edges[s_idx];
                let input = s_edge.input;
                let target =
                    targets[input.get()].ok_or(ExactNoteBuildError::InconsistentInput { input })?;
                let Some((start_tick, end_tick)) = musical_span(dispositions, input) else {
                    return Err(ExactNoteBuildError::InconsistentInput { input });
                };
                charge_work(&mut work, held.len())?;

                if target.articulation == Articulation::Polyphonic {
                    arrays::push(
                        &mut expanded,
                        Edge {
                            position: s_edge.position,
                            tick: s_edge.tick,
                            kind: EdgeKind::Start,
                            input,
                        },
                        "mono transitions",
                    )?;
                    if let Some(book) = steal_book.as_mut()
                        && let Some(reference) = references[input.get()]
                        && let Opened::Stole(victim) = book.open_for_plan_with::<arrays::Fixed>(
                            pos.as_u64(),
                            NoteAddress {
                                slot: target.slot,
                                key: target.key,
                                reference: Some(reference),
                            },
                            input,
                            Some(plan),
                        )?
                    {
                        for entry in &mut held {
                            if entry.anchor == victim.tag {
                                entry.stolen = true;
                            }
                        }
                    }
                    arrays::push(
                        &mut held,
                        HeldPhrase {
                            input,
                            anchor: input,
                            start_tick,
                            end_tick,
                            rank: logical_rank[input.get()],
                            claimed_at_pos: false,
                            stolen: false,
                        },
                        "mono held notes",
                    )?;
                    continue;
                }

                let previous = held.iter().rposition(|other| {
                    targets[other.input.get()]
                        .is_some_and(|t| plan.same_phrase_scope(t.slot, target.slot))
                });
                let anchor = previous.map_or(input, |i| held[i].anchor);
                if target.articulation == Articulation::Unison {
                    if let Some(prev_idx) = previous {
                        let old = held.remove(prev_idx);
                        arrays::push(
                            &mut expanded,
                            Edge {
                                position: s_edge.position,
                                tick: s_edge.tick,
                                kind: EdgeKind::PhraseEnd(old.anchor),
                                input: old.input,
                            },
                            "mono transitions",
                        )?;
                        retired[old.input.get()] = true;
                    }
                    arrays::push(
                        &mut held,
                        HeldPhrase {
                            input,
                            anchor: input,
                            start_tick,
                            end_tick,
                            rank: logical_rank[input.get()],
                            claimed_at_pos: false,
                            stolen: false,
                        },
                        "mono held notes",
                    )?;
                    arrays::push(
                        &mut expanded,
                        Edge {
                            position: s_edge.position,
                            tick: s_edge.tick,
                            kind: EdgeKind::Start,
                            input,
                        },
                        "mono transitions",
                    )?;
                    continue;
                }
                if target.articulation == Articulation::Legato {
                    arrays::push(
                        &mut held,
                        HeldPhrase {
                            input,
                            anchor,
                            start_tick,
                            end_tick,
                            rank: logical_rank[input.get()],
                            claimed_at_pos: false,
                            stolen: false,
                        },
                        "mono held notes",
                    )?;
                    if previous.is_some() {
                        arrays::push(
                            &mut expanded,
                            Edge {
                                position: s_edge.position,
                                tick: s_edge.tick,
                                kind: EdgeKind::Repitch(anchor),
                                input,
                            },
                            "mono transitions",
                        )?;
                        continue;
                    }
                } else {
                    if let Some(prev_idx) = previous {
                        let old = held[prev_idx];
                        arrays::push(
                            &mut expanded,
                            Edge {
                                position: s_edge.position,
                                tick: s_edge.tick,
                                kind: EdgeKind::PhraseEnd(old.anchor),
                                input: old.input,
                            },
                            "mono transitions",
                        )?;
                    }
                    arrays::push(
                        &mut held,
                        HeldPhrase {
                            input,
                            anchor: input,
                            start_tick,
                            end_tick,
                            rank: logical_rank[input.get()],
                            claimed_at_pos: false,
                            stolen: false,
                        },
                        "mono held notes",
                    )?;
                }
                arrays::push(
                    &mut expanded,
                    Edge {
                        position: s_edge.position,
                        tick: s_edge.tick,
                        kind: EdgeKind::Start,
                        input,
                    },
                    "mono transitions",
                )?;
            }

            for entry in &mut held {
                entry.claimed_at_pos = false;
            }
            batch_start = batch_end;
        }
        edges = expanded;
    }
    let count = edges.len();
    if count > limits.events.get() {
        return Err(ExactNoteBuildError::Events {
            required: ExactNoteEventCount::new(count),
            capacity: limits.events,
        });
    }
    let mut events = arrays::reserve(count, "projected events")?;
    let mut event_inputs = arrays::reserve(count, "projected origins")?;
    let mut current = if mono {
        arrays::filled(dispositions.len(), None, "mono sounding references")?
    } else {
        Vec::new()
    };
    let mut used_initial = if mono {
        arrays::filled(dispositions.len(), false, "mono initial reference flags")?
    } else {
        Vec::new()
    };
    for edge in edges {
        let missing = || ExactNoteBuildError::InconsistentInput { input: edge.input };
        let target = targets
            .get(edge.input.get())
            .copied()
            .flatten()
            .ok_or_else(missing)?;
        let note = references
            .get(edge.input.get())
            .copied()
            .flatten()
            .ok_or_else(missing)?;
        let payload = match edge.kind {
            EdgeKind::Repitch(anchor) => {
                let root = targets[anchor.get()].ok_or_else(missing)?;
                let occurrence = if mono {
                    current[anchor.get()].ok_or_else(missing)?
                } else {
                    references[anchor.get()].ok_or_else(missing)?
                };
                references[edge.input.get()] = Some(occurrence);
                if mono {
                    used_initial[edge.input.get()] = true;
                }
                ExactCompiledPayload::Expression {
                    slot: root.slot,
                    key: root.key,
                    note: occurrence,
                    expression: crate::controller::NoteExpression::Legato {
                        key: target.key,
                        velocity: target.velocity,
                        articulation: target.prepared_articulation,
                    },
                }
            }
            EdgeKind::PhraseEnd(anchor) => {
                let root = targets[anchor.get()].ok_or_else(missing)?;
                let occurrence = if mono {
                    current[anchor.get()].take().ok_or_else(missing)?
                } else {
                    references[anchor.get()].ok_or_else(missing)?
                };
                ExactCompiledPayload::NoteOff {
                    slot: root.slot,
                    key: root.key,
                    note: occurrence,
                }
            }
            EdgeKind::Start => {
                let active = if mono {
                    let already = &mut used_initial[edge.input.get()];
                    let issued = if *already { issuer.issue()? } else { note };
                    *already = true;
                    current[edge.input.get()] = Some(issued);
                    issued
                } else {
                    note
                };
                ExactCompiledPayload::NoteOn {
                    slot: target.slot,
                    key: target.key,
                    velocity: target.velocity,
                    note: active,
                    articulation: target.prepared_articulation,
                }
            }
            EdgeKind::Release => ExactCompiledPayload::NoteOff {
                slot: target.slot,
                key: target.key,
                note,
            },
        };
        arrays::push(
            &mut events,
            ExactPlanEvent::new(edge.position, payload),
            "projected events",
        )?;
        arrays::push(
            &mut event_inputs,
            ExactEventOrigin::Note(edge.input),
            "projected origins",
        )?;
    }
    let (stream, event_inputs) = if controls.is_empty() {
        match AdmittedExactCompiledStream::admit(plan, &issuer, &events) {
            Ok(stream) => (stream, event_inputs),
            Err(cause) => {
                return Err(ExactNoteAdmissionFailure {
                    cause,
                    event_inputs,
                }
                .into());
            }
        }
    } else {
        let total = events
            .len()
            .checked_add(controls.len())
            .ok_or(ExactNoteBuildError::EventCountOverflow)?;
        if total > limits.events.get() {
            return Err(ExactNoteBuildError::Events {
                required: ExactNoteEventCount::new(total),
                capacity: limits.events,
            });
        }
        let mut merged = arrays::reserve(total, "merged exact events")?;
        let mut merged_origins = arrays::reserve(total, "merged exact origins")?;
        let mut ni = 0usize;
        let mut ci = 0usize;
        while ni < events.len() && ci < controls.len() {
            if controls[ci].position() <= events[ni].position() {
                arrays::push(&mut merged, controls[ci], "merged exact events")?;
                arrays::push(
                    &mut merged_origins,
                    ExactEventOrigin::Control(ci),
                    "merged exact origins",
                )?;
                ci += 1;
            } else {
                arrays::push(&mut merged, events[ni], "merged exact events")?;
                arrays::push(
                    &mut merged_origins,
                    event_inputs[ni],
                    "merged exact origins",
                )?;
                ni += 1;
            }
        }
        while ci < controls.len() {
            arrays::push(&mut merged, controls[ci], "merged exact events")?;
            arrays::push(
                &mut merged_origins,
                ExactEventOrigin::Control(ci),
                "merged exact origins",
            )?;
            ci += 1;
        }
        while ni < events.len() {
            arrays::push(&mut merged, events[ni], "merged exact events")?;
            arrays::push(
                &mut merged_origins,
                event_inputs[ni],
                "merged exact origins",
            )?;
            ni += 1;
        }
        match AdmittedExactCompiledStream::admit(plan, &issuer, &merged) {
            Ok(stream) => (stream, merged_origins),
            Err(cause) => {
                return Err(ExactNoteAdmissionFailure {
                    cause,
                    event_inputs: merged_origins,
                }
                .into());
            }
        }
    };
    Ok(AdmittedProjectedNotes {
        projection,
        references,
        event_inputs,
        stream,
        work,
    })
}

#[cfg(test)]
mod storage_tests;
