//! Full matrix owner/role identity beside actual immutable Core modulation records.
mod identity;
mod routes;
mod targets;
use super::*;
pub use identity::{LoweredModulation, ModGridTargetIdentity, NativeModulationIdentity};
use perty_engine::ir::{IrModulation, ModulationDepth, ModulationUnit, ParameterId, parameters};
use perty_engine::script::ParameterRead;
use perty_project::choices::MacroSource;
use perty_project::mod_matrix::{ModMatrixPosition, ModulationParameterLayer, ModulationSource};
use perty_project::parameter_reference::ParameterSelector;
use perty_project::scripts::ScriptDefinition;
pub(super) use perty_project::voice_signals::is_intrinsic_control_source as is_control_modulation_source;
#[cfg(test)]
use routes::stable_sort_routes;
pub(super) use routes::{Route, RouteSource, RouteStorageQuote, routes};
#[cfg(test)]
use targets::native_key;
pub(super) use targets::{physical_field, resolve_parameter_target};

/// Modulation depth scales (at unity control amount) for the native
/// owned-patch modulation matrix targets.
pub const CUTOFF_MOD_SEMITONES: f32 = 48.0;
pub(crate) const PITCH_MOD_SEMITONES: f32 = 1.0;
pub(crate) const DETUNE_MOD_SEMITONES: f32 = 1.0;
pub(crate) const FREQUENCY_MOD_SEMITONES: f32 = 12.0;
pub(crate) const LFO_RATE_MOD_SEMITONES: f32 = 48.0;
pub(crate) const AMP_LEVEL_MOD_DECIBELS: f32 = 24.0;
pub(crate) const SAMPLER_LEVEL_MOD_DECIBELS: f32 = 24.0;
pub(crate) const SAMPLER_PITCH_MOD_SEMITONES: f32 = 12.0;

pub(super) fn map_parameter_layer(layer: ModulationParameterLayer) -> ParameterRead {
    match layer {
        ModulationParameterLayer::Base => ParameterRead::Base,
        ModulationParameterLayer::Automated => ParameterRead::Automated,
        ModulationParameterLayer::PreviousResolved => ParameterRead::PreviousResolved,
    }
}

#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_modulation_original.rs"]
pub(super) mod original;
#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_route_storage_tests.rs"]
mod storage_tests;
