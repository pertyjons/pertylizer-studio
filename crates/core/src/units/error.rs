//! Error type returned when constructing or converting a [`crate`] unit fails.

use thiserror::Error;

/// Failure to construct or convert a `perty_core` unit or identity value.
///
/// Every variant names the rejecting type and carries the exact rejected value
/// without lossy narrowing so boundary diagnostics can report what failed.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum UnitError {
    /// A single-precision float was `NaN`, `+inf`, or `-inf`.
    #[error("{unit} must be finite, got {value}")]
    NotFinite {
        /// The unit type that refused the value.
        unit: &'static str,
        /// The rejected non-finite value.
        value: f32,
    },

    /// A double-precision float was `NaN`, `+inf`, or `-inf`.
    #[error("{unit} must be finite, got {value}")]
    NotFiniteF64 {
        /// The unit type that refused the value.
        unit: &'static str,
        /// The rejected non-finite value.
        value: f64,
    },

    /// A single-precision float was zero or negative where the domain requires `> 0`.
    #[error("{unit} must be greater than zero, got {value}")]
    NotPositive {
        /// The unit type that refused the value.
        unit: &'static str,
        /// The rejected value.
        value: f32,
    },

    /// A double-precision float was zero or negative where the domain requires `> 0`.
    #[error("{unit} must be greater than zero, got {value}")]
    NotPositiveF64 {
        /// The unit type that refused the value.
        unit: &'static str,
        /// The rejected value.
        value: f64,
    },

    /// A single-precision float was below zero where the domain requires `>= 0`.
    #[error("{unit} must not be negative, got {value}")]
    Negative {
        /// The unit type that refused the value.
        unit: &'static str,
        /// The rejected value.
        value: f32,
    },

    /// A single-precision float fell outside the closed interval `[min, max]`.
    #[error("{unit} must be within {min}..={max}, got {value}")]
    OutsideRange {
        /// The unit type that refused the value.
        unit: &'static str,
        /// The rejected value.
        value: f32,
        /// The lowest admissible value.
        min: f32,
        /// The highest admissible value.
        max: f32,
    },

    /// A positive `f64` tempo was so small that its beat period (`60.0 / bpm`)
    /// overflowed to infinity (ADR-0049).
    #[error("Bpm {bpm} has a non-finite beat period (60.0 / bpm overflows)")]
    NonFiniteBeatPeriod {
        /// The rejected tempo in beats per minute.
        bpm: f64,
    },

    /// An integer unit was zero where the domain requires a positive integer.
    #[error("{unit} must be greater than zero, got 0")]
    ZeroInteger {
        /// The unit type that refused zero.
        unit: &'static str,
    },

    /// An 8-bit integer fell outside the closed interval `min..=max`.
    #[error("{unit} must be within {min}..={max}, got {value}")]
    OutOfRangeU8 {
        /// The unit type that refused the value.
        unit: &'static str,
        /// The rejected value.
        value: u8,
        /// The lowest admissible value.
        min: u8,
        /// The highest admissible value.
        max: u8,
    },
}
