//! Compile immutable native project captures for offline and live execution, plus
//! off-thread audio analysis and renderer-agnostic 2D audio visualization (`ADR-0027`).
#[cfg(feature = "test-fixtures")]
extern crate self as perty_render;

pub mod analysis;
pub mod owned_patch;
pub mod sampler_core_bridge;
pub mod service;
#[cfg(feature = "test-fixtures")]
pub mod test_fixtures;
pub mod viz;

#[cfg(test)]
mod tests;
