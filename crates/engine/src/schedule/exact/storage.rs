//! Exact admission's new arrays plus its fresh identity partition and shared lifecycle.
use super::{AtPlanTime, ExactNoteReference, ExactPlanEvent, Lifetime};
use crate::{
    identity::{IdentityConstructionStorageQuote, IdentityStorageError},
    plan::CompiledPlan,
    quantities::PreparedBytes,
    schedule::{ScheduleEventCount, ScheduleStorageError, ScheduleStorageQuote, storage as arrays},
    time::PlanPosition,
};
pub(super) struct LifetimeEntry {
    pub(super) reference: ExactNoteReference,
    pub(super) lifetime: Lifetime,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ExactAdmissionStorageQuote {
    events: ScheduleEventCount,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl ExactAdmissionStorageQuote {
    /// Readonly backing bound. Borrowed input/plan and later clones are separate owners.
    pub fn for_plan(
        plan: &CompiledPlan,
        events: ScheduleEventCount,
    ) -> Result<Self, ScheduleStorageError> {
        let (_, capacity) = super::super::compiled_capacity(plan);
        let mut quote = Self::for_producers(
            events,
            plan.note_producer_ranges(),
            crate::quantities::HeldNoteCount::measured(capacity),
            plan.stealing(),
        )?;
        let policy = crate::identity::IdentityGroupStorageQuote::for_plan(plan).map_err(
            |error| match error {
                IdentityStorageError::Layout => ScheduleStorageError::Layout,
                IdentityStorageError::Allocation(name) => ScheduleStorageError::Allocation(name),
                IdentityStorageError::Capacity(name) => ScheduleStorageError::Capacity(name),
            },
        )?;
        quote.construction = arrays::add(quote.construction, policy.construction_backing_bound())?;
        Ok(quote)
    }
    /// Layout only: producer ranges, compiled capacity and stealing policy.
    /// Instrument-group policy backing is excluded; this pre-plan shape has no
    /// note targets or group grants. Grouped callers must add a plan-aware policy
    /// construction quote, including on the admitted exclusive compiled path.
    pub fn for_producers(
        events: ScheduleEventCount,
        ranges: &[crate::quantities::HeldNoteCount],
        compiled: crate::quantities::HeldNoteCount,
        policy: crate::ir::StealingPolicy,
    ) -> Result<Self, ScheduleStorageError> {
        let n = events.get();
        let retained = arrays::bytes::<ExactPlanEvent>(n)?;
        let mut construction = retained;
        for bytes in [
            arrays::bytes::<PlanPosition>(n)?,
            arrays::bytes::<LifetimeEntry>(n)?,
            arrays::bytes::<AtPlanTime>(n)?,
        ] {
            construction = arrays::add(construction, bytes)?;
        }
        let identity =
            IdentityConstructionStorageQuote::for_ranges(ranges).map_err(|error| match error {
                IdentityStorageError::Layout => ScheduleStorageError::Layout,
                IdentityStorageError::Allocation(name) => ScheduleStorageError::Allocation(name),
                IdentityStorageError::Capacity(name) => ScheduleStorageError::Capacity(name),
            })?;
        construction = arrays::add(construction, identity.table_construction_backing_bound())?;
        construction = arrays::add(
            construction,
            ScheduleStorageQuote::for_producer(events, compiled, policy)?.commit_backing_bound(),
        )?;
        Ok(Self {
            events,
            construction,
            retained,
        })
    }
    pub const fn events(self) -> ScheduleEventCount {
        self.events
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
pub(super) fn reference_cmp(a: ExactNoteReference, b: ExactNoteReference) -> std::cmp::Ordering {
    a.issuer
        .as_u64()
        .cmp(&b.issuer.as_u64())
        .then(a.ordinal.cmp(&b.ordinal))
}
pub(super) fn insert<T>(
    out: &mut Vec<T>,
    index: usize,
    value: T,
    name: &'static str,
) -> Result<(), ScheduleStorageError> {
    if out.len() == out.capacity() || index > out.len() {
        return Err(ScheduleStorageError::Capacity(name));
    }
    out.insert(index, value);
    Ok(())
}
