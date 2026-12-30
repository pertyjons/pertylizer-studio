//! Shared audio coordinate scales with bidirectional domain ↔ normalized `[0.0, 1.0]` mapping
//! and formatted axis ticks/hover readouts.
mod decibel;
mod frequency;
mod linear;
mod time;
pub use decibel::DecibelScale;
pub use frequency::LogFrequencyScale;
pub use linear::LinearScale;
pub use time::{TimeScale, TimeUnit};

use thiserror::Error;

/// Error constructing an invalid 2D visualization scale or viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum VizError {
    /// Scale bounds are non-finite or inverted (`min >= max`).
    #[error("invalid bounds for {field}")]
    InvalidBounds { field: &'static str },
    /// Logarithmic scale requires strictly positive minimum frequency.
    #[error("logarithmic scale requires strictly positive bounds")]
    NonPositiveLogBound,
    /// Discrete visualization dimension lies outside its bounded domain.
    #[error("{field} must lie within {min}..={max}")]
    OutOfRange {
        field: &'static str,
        min: usize,
        max: usize,
    },
}

/// One labeled or unlabeled gridline tick along an axis in normalized `[0.0, 1.0]` space.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct AxisTick {
    /// Position along the axis in `[0.0, 1.0]`.
    pub norm: f32,
    /// Major ticks carry labels and heavier lines; minor ticks are subtle guides.
    pub major: bool,
    /// Human-readable tick label (empty for unlabeled minor ticks).
    pub label: String,
}
