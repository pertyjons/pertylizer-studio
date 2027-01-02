//! Actual saved channel, return and master chains using qualified Core effect laws.
mod chain;
mod detectors;
mod nodes;
use super::*;
pub(super) use chain::{PreparedChain, source_budget};
use detectors::count;
pub(super) use detectors::{
    DetectorListener, DetectorScope, DetectorWiring, Detectors, all_detector_sources,
    connect_chain_detectors, connect_instrument_detectors, connect_standalone_master_detectors,
    detector_edge_count, external_detector_nodes, listens_outside,
};
pub(super) use nodes::kind;
use perty_engine::ir::GraphIrBuilder;
