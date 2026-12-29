//! Immutable plan-bound instrument shares. Each producer owns disjoint physical
//! subranges; aliases carry no mutable quota state.
mod hot;
use super::{IdentityError, ProducerId, Range};
use crate::{
    logical::LogicalInstrumentIdentity,
    plan::{CompiledPlan, PlanId},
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
    producers: usize,
    lookup: Vec<Option<Range>>,
}

impl GroupPolicy {
    pub(super) fn prepare(plan: &CompiledPlan) -> Result<Option<Arc<Self>>, IdentityError> {
        if !plan.has_voice_group_policy() {
            if !plan.voice_group_grants().is_empty() {
                return Err(IdentityError::GroupPolicyLayout);
            }
            return Ok(None);
        }
        let mut targets = Vec::new();
        for target in plan.note_targets() {
            if target.scope_instrument.is_none() {
                return Err(IdentityError::GroupPolicyLayout);
            }
            targets.push(target.scope_instrument);
        }
        let mut grants = Vec::new();
        for grant in plan.voice_group_grants() {
            if plan
                .note_producer_ranges()
                .get(usize::from(grant.producer().as_u16()))
                .is_none()
            {
                return Err(IdentityError::GroupPolicyLayout);
            }
            grants.push(GroupRange {
                instrument: grant.instrument(),
                producer: grant.producer(),
                span: Range {
                    start: 0,
                    len: grant.notes().get(),
                },
            });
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
        let producers = plan.note_producer_ranges().len();
        let mut lookup = Vec::new();
        for target in &targets {
            let instrument = target.ok_or(IdentityError::GroupPolicyLayout)?;
            for index in 0..producers {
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
                lookup.push(span);
            }
        }
        Ok(Some(Arc::new(Self {
            plan: plan.id(),
            targets,
            producers,
            lookup,
        })))
    }
}

#[cfg(test)]
pub(super) mod tests;
