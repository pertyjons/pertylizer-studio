//! Cold, bijective authored parameter groups and borrowed prospective note bindings.
//!
//! The structural law never retags by numeric position. A note maps through its
//! authored node and a parameter group through its authored `(node, parameter)`
//! address; both maps are injective and carry their inverse, so the hot lookup proves
//! the round trip before it answers.
use super::{CompiledPlan, ContinuationError, ParameterSlot, PlanId, note_binding::NoteBindings};
use crate::quantities::{PreparedBytes, RecordCount};

mod hot;

#[derive(Debug)]
#[must_use]
pub(crate) struct ParameterBindings {
    old: PlanId,
    new: PlanId,
    /// By old group-head index; interior rows and unmapped groups are `None`.
    destinations: Vec<Option<ParameterSlot>>,
    /// By new group-head index, the inverse of `destinations`.
    sources: Vec<Option<ParameterSlot>>,
}

impl ParameterBindings {
    /// Records this preparation walks and the hot lookup tables it retains.
    pub(crate) fn required_records(
        old: &CompiledPlan,
        new: &CompiledPlan,
    ) -> Result<usize, ContinuationError> {
        old.parameter_targets()
            .len()
            .checked_add(new.parameter_targets().len())
            .ok_or(ContinuationError::RecordLimit)
    }

    /// Map every surviving authored group whose complete row meaning is unchanged.
    ///
    /// A removed group, or one whose instance count, control, law, unit, smoothing, rate
    /// or controller role changed, has no binding: any prospective owner that still
    /// names it is refused by the acceptance pass rather than redirected. Callers that
    /// require a group to survive (scoped restoration) check that bijection separately.
    pub(crate) fn prepare(
        old: &CompiledPlan,
        new: &CompiledPlan,
        allowance: PreparedBytes,
        maximum_records: RecordCount,
    ) -> Result<Self, ContinuationError> {
        if old.id() == new.id() {
            return Err(ContinuationError::Binding);
        }
        let count = Self::required_records(old, new)?;
        if u64::try_from(count).map_err(|_| ContinuationError::RecordLimit)?
            > u64::from(maximum_records.get())
        {
            return Err(ContinuationError::RecordLimit);
        }
        let required = count
            .checked_mul(size_of::<Option<ParameterSlot>>())
            .and_then(|bytes| u64::try_from(bytes).ok())
            .ok_or(ContinuationError::Bytes)?;
        if required > allowance.get() {
            return Err(ContinuationError::Bytes);
        }
        let mut destinations = Vec::new();
        destinations
            .try_reserve_exact(old.parameter_targets().len())
            .map_err(|_| ContinuationError::Allocation)?;
        destinations.resize(old.parameter_targets().len(), None);
        let mut sources = Vec::new();
        sources
            .try_reserve_exact(new.parameter_targets().len())
            .map_err(|_| ContinuationError::Allocation)?;
        sources.resize(new.parameter_targets().len(), None);
        for address in old.parameter_addresses() {
            if address.slot.plan() != old.id() {
                return Err(ContinuationError::Binding);
            }
            let from = old
                .parameter_targets()
                .get(address.slot.index())
                .ok_or(ContinuationError::Binding)?;
            let Some(destination) = new.resolve_parameter(address.node, address.parameter) else {
                continue;
            };
            let to = new
                .parameter_targets()
                .get(destination.index())
                .ok_or(ContinuationError::Binding)?;
            if destination.plan() != new.id() {
                return Err(ContinuationError::Binding);
            }
            // Node storage is deliberately relocated; the structural proof has
            // already checked authored bases. Compare every other field, including
            // any future row semantics, rather than maintaining a partial list.
            let mut normalized = *to;
            normalized.node = from.node;
            normalized.base = from.base;
            if *from != normalized {
                continue;
            }
            // Both tables are indexed by group head; a second claimant on either side
            // means the authored address table itself is inconsistent.
            if destinations
                .get(address.slot.index())
                .is_none_or(Option::is_some)
                || sources.get(destination.index()).is_none_or(Option::is_some)
            {
                return Err(ContinuationError::Binding);
            }
            destinations[address.slot.index()] = Some(destination);
            sources[destination.index()] = Some(address.slot);
        }
        let bindings = Self {
            old: old.id(),
            new: new.id(),
            destinations,
            sources,
        };
        if bindings.heap_bytes()? > allowance {
            return Err(ContinuationError::Bytes);
        }
        Ok(bindings)
    }

    pub(crate) fn heap_bytes(&self) -> Result<PreparedBytes, ContinuationError> {
        self.destinations
            .capacity()
            .checked_add(self.sources.capacity())
            .and_then(|count| count.checked_mul(size_of::<Option<ParameterSlot>>()))
            .and_then(|bytes| u64::try_from(bytes).ok())
            .map(PreparedBytes::measured)
            .ok_or(ContinuationError::Bytes)
    }
}

/// The packet owns both immutable maps; copying this view never copies an authority.
#[derive(Clone, Copy)]
#[must_use]
pub(crate) struct PlanBindings<'a> {
    notes: &'a NoteBindings,
    parameters: &'a ParameterBindings,
}

#[cfg(test)]
impl ParameterBindings {
    /// Redirect one old group for a negative control of the hot inverse check.
    pub(crate) fn replace_destination_for_test(
        &mut self,
        source: ParameterSlot,
        destination: Option<ParameterSlot>,
    ) -> bool {
        if source.plan() != self.old {
            return false;
        }
        let Some(slot) = self.destinations.get_mut(source.index()) else {
            return false;
        };
        *slot = destination;
        true
    }
}
