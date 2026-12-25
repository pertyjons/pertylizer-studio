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

/// Polymorphic wrapper over all shared audio visualization axis scales.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum AxisScale {
    Linear(LinearScale),
    LogFrequency(LogFrequencyScale),
    Decibel(DecibelScale),
    Time(TimeScale),
}

impl AxisScale {
    /// Map domain value into `[0.0, 1.0]`.
    #[must_use]
    pub fn domain_to_norm(self, value: f64) -> f32 {
        match self {
            Self::Linear(s) => s.domain_to_norm(value),
            Self::LogFrequency(s) => s.hz_to_norm(value),
            Self::Decibel(s) => s.db_to_norm(value),
            Self::Time(s) => s.time_to_norm(value),
        }
    }

    /// Map normalized `[0.0, 1.0]` coordinate back into domain units.
    #[must_use]
    pub fn norm_to_domain(self, norm: f32) -> f64 {
        match self {
            Self::Linear(s) => s.norm_to_domain(norm),
            Self::LogFrequency(s) => s.norm_to_hz(norm),
            Self::Decibel(s) => s.norm_to_db(norm),
            Self::Time(s) => s.norm_to_time(norm),
        }
    }

    /// Format a human-readable hover readout at `norm`.
    #[must_use]
    pub fn format_readout(self, norm: f32) -> String {
        match self {
            Self::Linear(s) => format!("{:.3}", s.norm_to_domain(norm)),
            Self::LogFrequency(s) => s.format_readout(norm),
            Self::Decibel(s) => s.format_readout(norm),
            Self::Time(s) => s.format_value(s.norm_to_time(norm)),
        }
    }
}
