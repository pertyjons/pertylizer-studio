//! Actual saved channel/master chains using the existing qualified Core effect laws.
mod chain;
mod detectors;
mod nodes;
use super::*;
#[cfg(test)]
use chain::ReadyEffect;
pub(super) use chain::{EffectStorageQuote, PreparedChain, source_budget};
use detectors::count;
pub(super) use detectors::{connect_detectors, detector_edge_count};
pub(super) use nodes::kind;
#[cfg(test)]
use nodes::parameter;
use perty_engine::{
    dynamics::{CompressorDetector, CompressorSettings},
    ir::GraphIrBuilder,
    quantities::{CutoffFrequency, DelayFeedback, DelayTime},
};

#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_effects_original.rs"]
mod original;
#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_effect_storage_tests.rs"]
mod storage_tests;
