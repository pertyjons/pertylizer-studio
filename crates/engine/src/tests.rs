//! Crate-wide tests that render complete plans.

mod arena_reuse;
mod envelope;
mod feedback;
mod filter;
mod glide;
mod inserts;
mod kernels;
#[cfg(feature = "simulated-ingress")]
mod live_allocation;
#[cfg(feature = "simulated-ingress")]
mod live_observation;
mod modulation;
mod oscillator;
pub(crate) mod render_allocation;
mod sampler;
mod tuning;
mod voices;
