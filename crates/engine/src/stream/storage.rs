//! Cold activation backing. Existing stream/plan ownership remains separate.
use super::*;
use crate::{
    identity::{IdentityConstructionStorageQuote, IdentityStorageError},
    quantities::{HeldNoteCount, ParameterValue, PreparedBytes},
    schedule::{ScheduleEventCount, ScheduleStorageError, ScheduleStorageQuote, storage as arrays},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct TransportActivationStorageQuote {
    input: ScheduleEventCount,
    expanded: ScheduleEventCount,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl TransportActivationStorageQuote {
    /// Includes history, loop checking, exact crossing expansion and the returned
    /// candidate. It borrows metadata; it builds no events or identity partitions.
    /// Existing control/renderer/input plan and stream views are separate charges.
    pub fn for_plan(
        plan: &CompiledPlan,
        input: ScheduleEventCount,
    ) -> Result<Self, ScheduleStorageError> {
        Self::for_mode(plan, input, crossing::CrossingMode::Expand)
    }
    pub(super) fn for_mode(
        plan: &CompiledPlan,
        input: ScheduleEventCount,
        mode: crossing::CrossingMode,
    ) -> Result<Self, ScheduleStorageError> {
        let schedule = ScheduleStorageQuote::for_plan(plan, input)?;
        let stamped = schedule.stamped_event_capacity().get();
        let expanded = match mode {
            crossing::CrossingMode::Expand => crossing::expanded_capacity(plan, stamped)?,
            crossing::CrossingMode::Logical => stamped,
        };
        let identity =
            IdentityConstructionStorageQuote::for_plan(plan).map_err(|error| match error {
                IdentityStorageError::Layout => ScheduleStorageError::Layout,
                IdentityStorageError::Allocation(name) => ScheduleStorageError::Allocation(name),
                IdentityStorageError::Capacity(name) => ScheduleStorageError::Capacity(name),
            })?;
        let indices = plan
            .note_producer_ranges()
            .iter()
            .try_fold(0usize, |n, range| {
                n.checked_add(
                    usize::try_from(range.get()).map_err(|_| ScheduleStorageError::Layout)?,
                )
                .ok_or(ScheduleStorageError::Layout)
            })?;
        let mut retained = arrays::bytes::<TransportActivation>(1)?;
        for term in [
            arrays::bytes::<crate::render::TimedEvent>(expanded)?,
            // A commit's outstanding list fits its prepared compiled range;
            // using the entire identity partition deliberately overcharges.
            arrays::bytes::<crate::identity::NoteIdentity>(indices)?,
            identity.table_retained_backing_bound(),
            arrays::bytes::<crate::render::TimedEvent>(plan.parameter_addresses().len())?,
            arrays::bytes::<Option<crate::identity::EndedNote>>(indices)?,
            arrays::bytes::<ProducerId>(1)?,
        ] {
            retained = arrays::add(retained, term)?;
        }
        let mut construction = retained;
        let rows = plan
            .note_targets()
            .len()
            .checked_mul(plan.parameter_targets().len())
            .ok_or(ScheduleStorageError::Layout)?;
        let repeat_positions = input
            .get()
            .checked_mul(3)
            .ok_or(ScheduleStorageError::Layout)?;
        for term in [
            arrays::bytes::<crossing::ActivationEvent>(input.get())?,
            arrays::bytes::<usize>(input.get())?,
            arrays::bytes::<Option<ParameterValue>>(plan.parameter_targets().len())?,
            arrays::bytes::<Option<ParameterValue>>(plan.parameter_targets().len())?,
            arrays::bytes::<Vec<usize>>(plan.note_targets().len())?,
            arrays::bytes::<usize>(rows)?,
            arrays::bytes::<u32>(plan.note_targets().len())?,
            arrays::bytes::<PlanPosition>(repeat_positions)?,
            schedule.commit_backing_bound(),
        ] {
            construction = arrays::add(construction, term)?;
        }
        if mode == crossing::CrossingMode::Expand {
            construction = arrays::add(construction, crossing::expansion_backing(plan, stamped)?)?;
        }
        // History/suffix plus the optional loop's two books. The outside loop
        // book never steals; the plan-policy ceiling still safely covers it.
        for _ in 0..4 {
            construction = arrays::add(construction, schedule.validation_backing_bound())?;
        }
        Ok(Self {
            input,
            expanded: ScheduleEventCount::new(expanded),
            construction,
            retained,
        })
    }
    pub const fn input_events(self) -> ScheduleEventCount {
        self.input
    }
    pub const fn expanded_events(self) -> ScheduleEventCount {
        self.expanded
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
pub(super) use crate::schedule::storage::filled;
pub(super) fn book(
    plan: &CompiledPlan,
    count: usize,
) -> Result<crate::schedule::OpenNotes<()>, ScheduleStorageError> {
    let capacity = plan
        .compiled_note_producer()
        .and_then(|producer| {
            plan.note_producer_ranges()
                .get(usize::from(producer.as_u16()))
        })
        .copied()
        .unwrap_or(HeldNoteCount::NONE);
    arrays::fixed_book(ScheduleEventCount::new(count), capacity, plan.stealing())
}

#[cfg(test)]
mod tests;
