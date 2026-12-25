//! Gain, decibel, and ratio unit types.

use std::cmp::Ordering;
use std::fmt;
use std::ops::Neg;

use crate::error::UnitError;

/// A linear gain multiplier (`f32`, finite, signed).
///
/// `1.0` is unity gain, `0.0` is silence, and negative values invert polarity.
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
pub struct Gain(f32);

impl Gain {
    /// Silence (0x multiplier).
    pub const SILENT: Self = Self(0.0);

    /// Unity gain (1x multiplier).
    pub const UNITY: Self = Self(1.0);

    /// Construct a linear gain multiplier.
    ///
    /// Refuses `NaN` and both infinities. Preserves the sign of `-0.0`.
    pub fn new(linear: f32) -> Result<Self, UnitError> {
        if !linear.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Gain",
                value: linear,
            });
        }
        Ok(Self(linear))
    }

    /// Return the underlying linear multiplier.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Cascade two linear gain factors (`self * rhs`), refusing overflow out of
    /// the finite domain.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, UnitError> {
        Self::new(self.0 * rhs.0)
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for Gain {
    type Error = UnitError;

    fn try_from(linear: f32) -> Result<Self, Self::Error> {
        Self::new(linear)
    }
}

impl Neg for Gain {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

impl fmt::Display for Gain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "x{}", self.0)
    }
}

/// A logarithmic level or gain offset in decibels (`f32`, finite, signed).
///
/// Unlike V1's `Decibels`, `-inf` is not admitted at the unit layer: every
/// floating-point unit in `perty_core` rejects non-finite values. Silence
/// or muting is represented explicitly by callers or by [`Gain::SILENT`].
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
pub struct Decibels(f32);

impl Decibels {
    /// Zero decibels (unity gain).
    pub const ZERO: Self = Self(0.0);

    /// Construct a decibel value.
    ///
    /// Refuses `NaN` and both infinities. Preserves the sign of `-0.0`.
    pub fn new(db: f32) -> Result<Self, UnitError> {
        if !db.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Decibels",
                value: db,
            });
        }
        Ok(Self(db))
    }

    /// Return the underlying value in decibels.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Add two decibel offsets (cascading gains on a log scale), refusing
    /// overflow out of the finite domain.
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

impl TryFrom<f32> for Decibels {
    type Error = UnitError;

    fn try_from(db: f32) -> Result<Self, Self::Error> {
        Self::new(db)
    }
}

impl Neg for Decibels {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

impl fmt::Display for Decibels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} dB", self.0)
    }
}

/// A strictly positive dimensionless ratio (`f32`, finite, `> 0.0`).
///
/// Used as the underlying unit for quantities such as compression ratios;
/// domain-specific floors and ceilings (for example, `1.0..=20.0`) live in the
/// owning contract one layer up.
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison; because
///   non-finite values cannot be constructed, `partial_cmp` always returns
///   `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering for deterministic
///   sorting.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Ratio(f32);

impl Ratio {
    /// Unity ratio (`1:1`).
    pub const UNITY: Self = Self(1.0);

    /// Construct a positive ratio.
    ///
    /// Refuses non-finite values, zero (`+0.0` and `-0.0`), and negative values.
    pub fn new(ratio: f32) -> Result<Self, UnitError> {
        if !ratio.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Ratio",
                value: ratio,
            });
        }
        if ratio <= 0.0 {
            return Err(UnitError::NotPositive {
                unit: "Ratio",
                value: ratio,
            });
        }
        Ok(Self(ratio))
    }

    /// Return the underlying ratio.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// IEEE-754 total ordering, suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for Ratio {
    type Error = UnitError;

    fn try_from(ratio: f32) -> Result<Self, Self::Error> {
        Self::new(ratio)
    }
}

impl fmt::Display for Ratio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:1", self.0)
    }
}
