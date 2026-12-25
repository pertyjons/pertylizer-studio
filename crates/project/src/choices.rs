//! Format-owned persisted catalogue choice enumerations for Core V2.
//!
//! Per ADR-0104 clause 4, `perty_project` owns each choice enum's persisted
//! wire spelling and editor presentation metadata independently of V1 `synth_core`.

use serde::{Deserialize, Serialize};

mod effects;
pub use effects::*;
mod filters;
pub use filters::*;
mod modulation;
pub use modulation::*;
mod oscillators;
pub use oscillators::*;
mod sampler;
pub use sampler::*;
mod sid;
pub use sid::*;
