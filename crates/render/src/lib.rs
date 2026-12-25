//! Compile immutable native project captures for offline and live execution, plus
//! off-thread audio analysis and renderer-agnostic 2D audio visualization (`ADR-0027`).
// White-box compiler controls run with their canonical model and importer fixtures.
pub mod analysis;
#[cfg(not(test))]
pub mod owned_patch;
#[cfg(not(test))]
pub mod sampler_core_bridge;
#[cfg(not(test))]
pub mod service;
pub mod viz;
