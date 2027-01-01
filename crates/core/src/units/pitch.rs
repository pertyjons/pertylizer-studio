//! Pitch-interval unit types (`Cents` and `Semitones`).
//!
//! Per ADR-0025, converting a note or pitch interval to a frequency depends on
//! the active tuning and belongs to the tuning and kernel layers, not here.

use std::cmp::Ordering;
use std::fmt;
use std::ops::Neg;

use super::UnitError;
use serde::{Deserialize, Serialize};

/// A pitch interval in cents (`f32`, finite, signed).
///
/// `100` cents equal `1` semitone; `1200` cents equal `1` octave.
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison
///   (`-0.0 == +0.0`); because non-finite values cannot be constructed,
///   `partial_cmp` always returns `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering (`-0.0 < +0.0`) for
///   deterministic sorting.
/// - The exact bit pattern given to [`Self::new`] is preserved, including `-0.0`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Cents(f32);

impl Cents {
    /// Zero cents (unison).
    pub const ZERO: Self = Self(0.0);

    /// One semitone (100 cents).
    pub const SEMITONE: Self = Self(100.0);

    /// One octave (1200 cents).
    pub const OCTAVE: Self = Self(1_200.0);

    /// Construct a pitch interval in cents.
    ///
    /// Refuses `NaN` and both infinities. Preserves the sign of `-0.0`.
    pub fn new(cents: f32) -> Result<Self, UnitError> {
        if !cents.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Cents",
                value: cents,
            });
        }
        Ok(Self(cents))
    }

    /// Return the underlying interval in cents.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Convert to [`Semitones`] using `semitones = cents / 100.0`.
    ///
    /// Infallible: dividing any finite `f32` by `100.0` remains finite (and
    /// preserves `-0.0`).
    pub fn to_semitones(self) -> Semitones {
        Semitones(self.0 / 100.0)
    }

    /// Add two intervals, refusing overflow out of the finite domain.
    pub fn checked_add(self, rhs: Self) -> Result<Self, UnitError> {
        Self::new(self.0 + rhs.0)
    }

    /// Subtract `rhs` from `self`, refusing overflow out of the finite domain.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, UnitError> {
        Self::new(self.0 - rhs.0)
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for Cents {
    type Error = UnitError;

    fn try_from(cents: f32) -> Result<Self, Self::Error> {
        Self::new(cents)
    }
}

impl TryFrom<Semitones> for Cents {
    type Error = UnitError;

    fn try_from(semitones: Semitones) -> Result<Self, Self::Error> {
        semitones.to_cents()
    }
}

impl Neg for Cents {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

impl fmt::Display for Cents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} cents", self.0)
    }
}

/// A pitch interval in semitones (`f32`, finite, signed).
///
/// `1` semitone equals `100` cents; `12` semitones equal `1` octave.
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison
///   (`-0.0 == +0.0`); because non-finite values cannot be constructed,
///   `partial_cmp` always returns `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering (`-0.0 < +0.0`) for
///   deterministic sorting.
/// - The exact bit pattern given to [`Self::new`] is preserved, including `-0.0`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Semitones(f32);

impl Semitones {
    /// Zero semitones (unison).
    pub const ZERO: Self = Self(0.0);

    /// One octave (12 semitones).
    pub const OCTAVE: Self = Self(12.0);

    /// Construct a pitch interval in semitones.
    ///
    /// Refuses `NaN` and both infinities. Preserves the sign of `-0.0`.
    pub fn new(semitones: f32) -> Result<Self, UnitError> {
        if !semitones.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Semitones",
                value: semitones,
            });
        }
        Ok(Self(semitones))
    }

    /// Return the underlying interval in semitones.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Convert to [`Cents`] using `cents = semitones * 100.0`.
    ///
    /// Refuses intervals large enough that `semitones * 100.0` overflows `f32`.
    pub fn to_cents(self) -> Result<Cents, UnitError> {
        Cents::new(self.0 * 100.0)
    }

    /// Add two intervals, refusing overflow out of the finite domain.
    pub fn checked_add(self, rhs: Self) -> Result<Self, UnitError> {
        Self::new(self.0 + rhs.0)
    }

    /// Subtract `rhs` from `self`, refusing overflow out of the finite domain.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, UnitError> {
        Self::new(self.0 - rhs.0)
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for Semitones {
    type Error = UnitError;

    fn try_from(semitones: f32) -> Result<Self, Self::Error> {
        Self::new(semitones)
    }
}

impl From<Cents> for Semitones {
    fn from(cents: Cents) -> Self {
        cents.to_semitones()
    }
}

impl Neg for Semitones {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

impl fmt::Display for Semitones {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} st", self.0)
    }
}

/// Authored integer octave offset.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
#[must_use]
pub struct Octaves(i32);
impl Octaves {
    /// No transposition.
    pub const ZERO: Self = Self(0);

    /// A signed number of octaves.
    pub const fn new(octaves: i32) -> Self {
        Self(octaves)
    }

    /// The number of octaves.
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        self.0
    }
}
impl From<i32> for Octaves {
    fn from(value: i32) -> Self {
        Self(value)
    }
}
impl From<Octaves> for i32 {
    fn from(value: Octaves) -> Self {
        value.0
    }
}
