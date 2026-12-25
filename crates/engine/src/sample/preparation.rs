//! Borrowed cold sampler preparation; production and failure controls share constructors.
use super::{
    SampleMap,
    prepared::{PreparedSamplerMap, PreparedSamplerZone},
    selection::{SelectionError, SelectionStorage},
};
use crate::ir::NodeId;

pub(crate) trait SamplerPreparation {
    fn reserve_zones(
        &mut self,
        _node: NodeId,
        zones: &mut Vec<PreparedSamplerZone>,
        count: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        zones.try_reserve_exact(count)
    }

    fn first_match(
        &mut self,
        _node: NodeId,
        zones: Box<[PreparedSamplerZone]>,
        map: &SampleMap,
    ) -> Result<PreparedSamplerMap, SelectionError> {
        PreparedSamplerMap::first_match(zones, map)
    }
}
pub(crate) struct NativeSamplerPreparation;
impl SamplerPreparation for NativeSamplerPreparation {}

pub(crate) fn selection_message(error: &SelectionError) -> &'static str {
    match error {
        SelectionError::Allocation {
            storage: SelectionStorage::Zones,
            ..
        } => "selector zone allocation failed",
        SelectionError::Allocation {
            storage: SelectionStorage::Runs,
            ..
        } => "selector run allocation failed",
        SelectionError::Allocation {
            storage: SelectionStorage::Boundaries,
            ..
        } => "selector boundary allocation failed",
        SelectionError::PreparedLimit { .. } => {
            "selector retained storage exceeds preflight layout"
        }
        SelectionError::ScratchLimit { .. } => "selector scratch storage exceeds preflight layout",
        _ => "selector preparation failed",
    }
}
