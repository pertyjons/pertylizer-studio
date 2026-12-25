//! New projected-builder arrays; inherited projection and opaque intent behavior are separate.
use super::{
    Edge, ExactEventOrigin, ExactNoteEventCount, ExactNoteTarget, HeldPhrase, ProjectedNoteIntent,
};
use crate::{
    plan::CompiledPlan,
    quantities::PreparedBytes,
    schedule::{
        OpenNote, ScheduleEventCount, ScheduleStorageError,
        exact::{ExactAdmissionStorageQuote, ExactNoteReference, ExactPlanEvent},
        storage as arrays,
    },
    tempo::projection::{
        IntervalProjectionDisposition, PreparedIntervalProjection, ProjectionInputCount,
        ProjectionInputIndex,
    },
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProjectedNoteStorageQuote {
    inputs: ProjectionInputCount,
    events: ExactNoteEventCount,
    construction: PreparedBytes,
    retained: PreparedBytes,
    failure: PreparedBytes,
}
impl ProjectedNoteStorageQuote {
    /// Counts shape without invoking intent methods or comparing their keys.
    pub fn for_projection<T: ProjectedNoteIntent>(
        plan: &CompiledPlan,
        projection: &PreparedIntervalProjection<T>,
    ) -> Result<Self, ScheduleStorageError> {
        let positive = projection
            .dispositions()
            .iter()
            .filter(|d| matches!(d, IntervalProjectionDisposition::Interval(_)))
            .count();
        Self::for_shape::<T::LogicalKey>(
            plan,
            projection.dispositions().len(),
            positive,
            T::ADMITS_MONOPHONIC,
        )
    }
    /// Conservative shape: every input emits two edges. No intent instance is inspected.
    pub fn for_capacity<T: ProjectedNoteIntent>(
        plan: &CompiledPlan,
        inputs: ProjectionInputCount,
    ) -> Result<Self, ScheduleStorageError> {
        Self::for_shape::<T::LogicalKey>(plan, inputs.get(), inputs.get(), T::ADMITS_MONOPHONIC)
    }
    /// Conservative pre-plan quote for producer capacities and stealing policy.
    /// Instrument-group backing is excluded: this shape has no note-target or
    /// grant metadata. Grouped callers must add the corresponding policy
    /// construction quote before preparation, including on the admitted exclusive
    /// compiled path.
    pub fn for_capacity_with_producers<T: ProjectedNoteIntent>(
        inputs: ProjectionInputCount,
        ranges: &[crate::quantities::HeldNoteCount],
        compiled: crate::quantities::HeldNoteCount,
        policy: crate::ir::StealingPolicy,
    ) -> Result<Self, ScheduleStorageError> {
        Self::for_capacity_with_producers_and_controls::<T>(inputs, 0, ranges, compiled, policy)
    }
    /// Conservative pre-plan quote including merged control events (`SetParameter`) alongside notes.
    pub fn for_capacity_with_producers_and_controls<T: ProjectedNoteIntent>(
        inputs: ProjectionInputCount,
        controls: usize,
        ranges: &[crate::quantities::HeldNoteCount],
        compiled: crate::quantities::HeldNoteCount,
        policy: crate::ir::StealingPolicy,
    ) -> Result<Self, ScheduleStorageError> {
        let note_events = inputs
            .get()
            .checked_mul(if T::ADMITS_MONOPHONIC { 4 } else { 2 })
            .ok_or(ScheduleStorageError::Layout)?;
        let total_events = note_events
            .checked_add(controls)
            .ok_or(ScheduleStorageError::Layout)?;
        let inner = ExactAdmissionStorageQuote::for_producers(
            ScheduleEventCount::new(total_events),
            ranges,
            compiled,
            policy,
        )?;
        let mut quote = Self::compose::<T::LogicalKey>(
            inputs.get(),
            note_events,
            total_events,
            inner,
            T::ADMITS_MONOPHONIC,
        )?;
        if controls > 0 {
            for extra in [
                arrays::bytes::<ExactPlanEvent>(total_events)?,
                arrays::bytes::<ExactEventOrigin>(total_events)?,
            ] {
                quote.construction = arrays::add(quote.construction, extra)?;
            }
        }
        Ok(quote)
    }
    fn for_shape<K: Ord + ?Sized>(
        plan: &CompiledPlan,
        n: usize,
        positive: usize,
        mono: bool,
    ) -> Result<Self, ScheduleStorageError> {
        let events = positive
            .checked_mul(if mono { 4 } else { 2 })
            .ok_or(ScheduleStorageError::Layout)?;
        let inner = ExactAdmissionStorageQuote::for_plan(plan, ScheduleEventCount::new(events))?;
        Self::compose::<K>(n, events, events, inner, mono)
    }
    fn compose<K: Ord + ?Sized>(
        n: usize,
        note_events: usize,
        total_events: usize,
        inner: ExactAdmissionStorageQuote,
        mono: bool,
    ) -> Result<Self, ScheduleStorageError> {
        let reference = arrays::bytes::<Option<ExactNoteReference>>(n)?;
        let failure = arrays::bytes::<ExactEventOrigin>(total_events)?;
        let retained = arrays::add(
            arrays::add(reference, failure)?,
            inner.retained_backing_bound(),
        )?;
        let mut construction = arrays::add(reference, failure)?;
        for bytes in [
            arrays::bytes::<Option<ExactNoteTarget>>(n)?,
            arrays::bytes::<(&K, ProjectionInputIndex)>(n)?,
            arrays::bytes::<Edge>(note_events)?,
            arrays::bytes::<ExactPlanEvent>(note_events)?,
            inner.construction_backing_bound(),
        ] {
            construction = arrays::add(construction, bytes)?;
        }
        if mono {
            let base_edges = note_events / 2;
            for bytes in [
                arrays::bytes::<Edge>(base_edges)?,
                arrays::bytes::<HeldPhrase>(n)?,
                arrays::bytes::<usize>(n)?,
                arrays::bytes::<bool>(n)?,
                arrays::bytes::<bool>(base_edges)?,
                arrays::bytes::<bool>(n)?,
                arrays::bytes::<OpenNote<ProjectionInputIndex>>(base_edges)?,
                arrays::bytes::<OpenNote<ProjectionInputIndex>>(base_edges)?,
                reference,
            ] {
                construction = arrays::add(construction, bytes)?;
            }
        }
        Ok(Self {
            inputs: ProjectionInputCount::new(n),
            events: ExactNoteEventCount::new(total_events),
            construction,
            retained,
            failure,
        })
    }
    pub const fn inputs(self) -> ProjectionInputCount {
        self.inputs
    }
    pub const fn events(self) -> ExactNoteEventCount {
        self.events
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_additional_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    pub const fn failure_backing_bound(self) -> PreparedBytes {
        self.failure
    }
}
