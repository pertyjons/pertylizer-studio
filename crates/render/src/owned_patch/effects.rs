//! Actual saved channel/master chains using the existing qualified Core effect laws.
mod chain;
mod detectors;
mod nodes;
use super::*;
pub(super) use chain::{PreparedChain, source_budget};
use detectors::count;
pub(super) use detectors::{Detectors, connect_detectors, detector_edge_count, listens_outside};
pub(super) use nodes::kind;
use perty_engine::{
    dynamics::{CompressorDetector, CompressorSettings},
    ir::GraphIrBuilder,
    quantities::{CutoffFrequency, DelayFeedback, DelayTime},
};
