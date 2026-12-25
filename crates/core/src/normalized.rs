//! Bounded normalized (`[0.0, 1.0]`) and bipolar (`[-1.0, 1.0]`) unit types.

use std::cmp::Ordering;
use std::fmt;
use std::ops::Neg;

use crate::error::UnitError;

/// A unit-interval value in `[0.0, 1.0]` (`f32`, finite).
///
/// [`Self::new`] refuses values outside `[0.0, 1.0]` and non-finite floats.
/// [`Self::saturating`] provides the documented saturating policy for
/// real-time audio and parameter paths where out-of-range inputs cannot fail.
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison
///   (`-0.0 == +0.0`); because non-finite values cannot be constructed,
///   `partial_cmp` always returns `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering (`-0.0 < +0.0`) for
///   deterministic sorting.
/// - In-range values keep their exact bit pattern, including `-0.0`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct NormalizedValue(f32);

impl NormalizedValue {
    /// Bottom of the range (`0.0`).
    pub const MIN: Self = Self(0.0);

    /// Zero (`0.0`), alias for [`Self::MIN`].
    pub const ZERO: Self = Self(0.0);

    /// Midpoint (`0.5`).
    pub const CENTER: Self = Self(0.5);

    /// Top of the range (`1.0`).
    pub const MAX: Self = Self(1.0);

    /// Full (`1.0`), alias for [`Self::MAX`].
    pub const FULL: Self = Self(1.0);

    /// Construct a normalized value in `[0.0, 1.0]`.
    ///
    /// Refuses non-finite values and values outside `[0.0, 1.0]`. Preserves
    /// the sign of `-0.0`.
    pub fn new(value: f32) -> Result<Self, UnitError> {
        if !value.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "NormalizedValue",
                value,
            });
        }
        if !(0.0..=1.0).contains(&value) {
            return Err(UnitError::OutsideRange {
                unit: "NormalizedValue",
                value,
                min: 0.0,
                max: 1.0,
            });
        }
        Ok(Self(value))
    }

    /// Construct a normalized value using documented saturation for real-time
    /// audio and parameter paths.
    ///
    /// - `NaN` maps to [`Self::ZERO`] (`0.0`).
    /// - Values `< 0.0` (including `-inf`) saturate to [`Self::MIN`] (`0.0`).
    /// - Values `> 1.0` (including `+inf`) saturate to [`Self::MAX`] (`1.0`).
    /// - In-range values (including `-0.0`) are preserved exactly.
    pub fn saturating(value: f32) -> Self {
        if value.is_nan() || value < 0.0 {
            Self::MIN
        } else if value > 1.0 {
            Self::MAX
        } else {
            Self(value)
        }
    }

    /// Return the underlying value in `[0.0, 1.0]`.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Map `[0.0, 1.0]` linearly onto `[-1.0, 1.0]` via `value * 2.0 - 1.0`.
    ///
    /// Infallible: `x * 2.0` is exact in IEEE-754 for `x in [0.0, 1.0]`, and
    /// subtracting `1.0` stays within `[-1.0, 1.0]`.
    pub fn to_bipolar(self) -> BipolarValue {
        BipolarValue(self.0 * 2.0 - 1.0)
    }

    /// Return the complement `1.0 - self` in `[0.0, 1.0]`.
    ///
    /// Infallible: `1.0 - x` stays within `[0.0, 1.0]` for every `x in [0.0, 1.0]`.
    pub fn invert(self) -> Self {
        Self(1.0 - self.0)
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for NormalizedValue {
    type Error = UnitError;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl fmt::Display for NormalizedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A bipolar unit value in `[-1.0, 1.0]` (`f32`, finite).
///
/// [`Self::new`] refuses values outside `[-1.0, 1.0]` and non-finite floats.
/// [`Self::saturating`] provides the documented saturating policy for
/// real-time audio and parameter paths where out-of-range inputs cannot fail.
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison
///   (`-0.0 == +0.0`); because non-finite values cannot be constructed,
///   `partial_cmp` always returns `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering (`-0.0 < +0.0`) for
///   deterministic sorting.
/// - In-range values keep their exact bit pattern, including `-0.0`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct BipolarValue(f32);

impl BipolarValue {
    /// Bottom of the range (`-1.0`).
    pub const MIN: Self = Self(-1.0);

    /// Neutral zero (`0.0`).
    pub const ZERO: Self = Self(0.0);

    /// Center (`0.0`), alias for [`Self::ZERO`].
    pub const CENTER: Self = Self(0.0);

    /// Top of the range (`1.0`).
    pub const MAX: Self = Self(1.0);

    /// Construct a bipolar value in `[-1.0, 1.0]`.
    ///
    /// Refuses non-finite values and values outside `[-1.0, 1.0]`. Preserves
    /// the sign of `-0.0`.
    pub fn new(value: f32) -> Result<Self, UnitError> {
        if !value.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "BipolarValue",
                value,
            });
        }
        if !(-1.0..=1.0).contains(&value) {
            return Err(UnitError::OutsideRange {
                unit: "BipolarValue",
                value,
                min: -1.0,
                max: 1.0,
            });
        }
        Ok(Self(value))
    }

    /// Construct a bipolar value using documented saturation for real-time
    /// audio and parameter paths.
    ///
    /// - `NaN` maps to [`Self::ZERO`] (`0.0`).
    /// - Values `< -1.0` (including `-inf`) saturate to [`Self::MIN`] (`-1.0`).
    /// - Values `> 1.0` (including `+inf`) saturate to [`Self::MAX`] (`1.0`).
    /// - In-range values (including `-0.0`) are preserved exactly.
    pub fn saturating(value: f32) -> Self {
        if value.is_nan() {
            Self::ZERO
        } else if value < -1.0 {
            Self::MIN
        } else if value > 1.0 {
            Self::MAX
        } else {
            Self(value)
        }
    }

    /// Return the underlying value in `[-1.0, 1.0]`.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Map `[-1.0, 1.0]` linearly onto `[0.0, 1.0]` via `(value + 1.0) * 0.5`.
    ///
    /// Infallible: `x + 1.0` stays in `[0.0, 2.0]` for `x in [-1.0, 1.0]`, and
    /// multiplying by `0.5` is exact and stays within `[0.0, 1.0]`.
    pub fn to_normalized(self) -> NormalizedValue {
        NormalizedValue((self.0 + 1.0) * 0.5)
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for BipolarValue {
    type Error = UnitError;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl Neg for BipolarValue {
    type Output = Self;

    fn neg(self) -> Self::Output {
        // `[-1.0, 1.0]` is symmetric around zero, so negation preserves the invariant.
        Self(-self.0)
    }
}

impl fmt::Display for BipolarValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
