//! Immutable plan-bound instrument shares. Each producer owns disjoint physical
//! subranges; aliases carry no mutable quota state and are charged as full views.
mod hot;
use super::{
    IdentityError, IdentityProducerCount, IdentityStorageError, ProducerId, Range, storage,
};
use crate::{
    logical::LogicalInstrumentIdentity,
    plan::{CompiledPlan, PlanId},
    quantities::PreparedBytes,
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
struct GroupRange {
    instrument: LogicalInstrumentIdentity,
    producer: ProducerId,
    span: Range,
}
#[derive(Debug)]
pub(super) struct GroupPolicy {
    plan: PlanId,
    targets: Vec<Option<LogicalInstrumentIdentity>>,
    producers: IdentityProducerCount,
    lookup: Vec<Option<Range>>,
}

/// Full immutable policy views and the separate cold sorting scratch.
/// Every retained alias pays the complete shared body and arrays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IdentityGroupStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl IdentityGroupStorageQuote {
    pub fn for_plan(plan: &CompiledPlan) -> Result<Self, IdentityStorageError> {
        if !plan.has_voice_group_policy() {
            return Ok(Self {
                construction: PreparedBytes::NONE,
                retained: PreparedBytes::NONE,
            });
        }
        Self::for_shape(
            crate::compile::storage::PreparationEntries::new(plan.note_targets().len()),
            crate::compile::storage::PreparationEntries::new(plan.voice_group_grants().len()),
            IdentityProducerCount::new(plan.note_producer_ranges().len()),
        )
    }
    /// Layout only. Semantic validation and plan identity issuance are separate.
    pub fn for_shape(
        targets: crate::compile::storage::PreparationEntries,
        grants: crate::compile::storage::PreparationEntries,
        producers: IdentityProducerCount,
    ) -> Result<Self, IdentityStorageError> {
        let cells = targets
            .get()
            .checked_mul(producers.get())
            .ok_or(IdentityStorageError::Layout)?;
        let retained = Self::retained_layout(targets.get(), cells)?;
        Ok(Self {
            construction: storage::add(retained, storage::bytes::<GroupRange>(grants.get())?)?,
            retained,
        })
    }
    // Both shape and observation use this layout; observation supplies actual
    // independent capacities and never derives one array's capacity from another.
    fn retained_layout(
        targets: usize,
        lookup: usize,
    ) -> Result<PreparedBytes, IdentityStorageError> {
        let arrays = storage::add(
            storage::bytes::<Option<LogicalInstrumentIdentity>>(targets)?,
            storage::bytes::<Option<Range>>(lookup)?,
        )?;
        let body = storage::add(
            storage::bytes::<usize>(2)?,
            storage::bytes::<GroupPolicy>(1)?,
        )?;
        storage::add(body, arrays)
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_view_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
impl GroupPolicy {
    pub(super) fn prepare(plan: &CompiledPlan) -> Result<Option<Arc<Self>>, IdentityError> {
        if !plan.has_voice_group_policy() {
            if !plan.voice_group_grants().is_empty() {
                return Err(IdentityError::GroupPolicyLayout);
            }
            return Ok(None);
        }
        let _quote = IdentityGroupStorageQuote::for_plan(plan)?;
        let mut targets = storage::reserve(plan.note_targets().len(), "identity group targets")?;
        for target in plan.note_targets() {
            if target.scope_instrument.is_none() {
                return Err(IdentityError::GroupPolicyLayout);
            }
            storage::push(
                &mut targets,
                target.scope_instrument,
                "identity group targets",
            )?;
        }
        let mut grants =
            storage::reserve(plan.voice_group_grants().len(), "identity group grants")?;
        for grant in plan.voice_group_grants() {
            if plan
                .note_producer_ranges()
                .get(usize::from(grant.producer().as_u16()))
                .is_none()
            {
                return Err(IdentityError::GroupPolicyLayout);
            }
            storage::push(
                &mut grants,
                GroupRange {
                    instrument: grant.instrument(),
                    producer: grant.producer(),
                    span: Range {
                        start: 0,
                        len: grant.notes().get(),
                    },
                },
                "identity group grants",
            )?;
        }
        grants.sort_unstable_by_key(|grant| (grant.producer, grant.instrument));
        if grants.windows(2).any(|pair| {
            pair[0].producer == pair[1].producer && pair[0].instrument == pair[1].instrument
        }) {
            return Err(IdentityError::GroupPolicyLayout);
        }
        let mut base = 0u32;
        for (index, range) in plan.note_producer_ranges().iter().enumerate() {
            let producer = ProducerId::new(
                u16::try_from(index).map_err(|_| IdentityError::GroupPolicyLayout)?,
            );
            let end = base
                .checked_add(range.get())
                .filter(|end| *end <= super::INDEX_SPACE)
                .ok_or(IdentityError::GroupPolicyLayout)?;
            let mut cursor = base;
            for grant in grants.iter_mut().filter(|grant| grant.producer == producer) {
                if grant.span.len == 0 {
                    return Err(IdentityError::GroupPolicyLayout);
                }
                grant.span.start = cursor;
                cursor = cursor
                    .checked_add(grant.span.len)
                    .filter(|cursor| *cursor <= end)
                    .ok_or(IdentityError::GroupPolicyLayout)?;
            }
            if cursor != end {
                return Err(IdentityError::GroupPolicyLayout);
            }
            base = end;
        }
        let producers = IdentityProducerCount::new(plan.note_producer_ranges().len());
        let cells = targets
            .len()
            .checked_mul(producers.get())
            .ok_or(IdentityStorageError::Layout)?;
        let mut lookup = storage::reserve(cells, "identity group note ranges")?;
        for target in &targets {
            let instrument = target.ok_or(IdentityError::GroupPolicyLayout)?;
            for index in 0..producers.get() {
                let producer = ProducerId::new(
                    u16::try_from(index).map_err(|_| IdentityError::GroupPolicyLayout)?,
                );
                let span = grants
                    .binary_search_by_key(&(producer, instrument), |grant| {
                        (grant.producer, grant.instrument)
                    })
                    .ok()
                    .and_then(|index| grants.get(index))
                    .map(|grant| grant.span);
                storage::push(&mut lookup, span, "identity group note ranges")?;
            }
        }
        // Only the indexed policy survives. Sorting scratch is not an alias fee.
        drop(grants);
        Ok(Some(Arc::new(Self {
            plan: plan.id(),
            targets,
            producers,
            lookup,
        })))
    }
    pub(super) fn retained_backing_bytes(&self) -> Result<PreparedBytes, IdentityStorageError> {
        IdentityGroupStorageQuote::retained_layout(self.targets.capacity(), self.lookup.capacity())
    }
}

#[cfg(test)]
pub(super) mod tests;
