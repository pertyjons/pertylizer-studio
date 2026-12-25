//! Time duration and tempo unit types.

use std::cmp::Ordering;
use std::fmt;

use crate::error::UnitError;

/// A non-negative duration in seconds (`f32`, finite, `>= 0.0`).
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison
///   (`-0.0 == +0.0`); because non-finite values cannot be constructed,
///   `partial_cmp` always returns `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering (`-0.0 < +0.0`) for
///   deterministic sorting.
/// - The exact bit pattern given to [`Self::new`] is preserved, including
///   `-0.0` (which satisfies `-0.0 >= 0.0` in IEEE-754).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Seconds(f32);

impl Seconds {
    /// Zero duration (instantaneous).
    pub const ZERO: Self = Self(0.0);

    /// One second.
    pub const ONE: Self = Self(1.0);

    /// Construct a duration in seconds.
    ///
    /// Refuses non-finite values and values strictly below zero. Preserves the
    /// sign of `-0.0`.
    pub fn new(seconds: f32) -> Result<Self, UnitError> {
        if !seconds.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Seconds",
                value: seconds,
            });
        }
        if seconds < 0.0 {
            return Err(UnitError::Negative {
                unit: "Seconds",
                value: seconds,
            });
        }
        Ok(Self(seconds))
    }

    /// Convert a [`Milliseconds`] duration to seconds using `1 s = 1000 ms`.
    ///
    /// Infallible: dividing a finite non-negative `f32` by `1000.0` stays finite
    /// and non-negative.
    pub fn from_milliseconds(ms: Milliseconds) -> Self {
        ms.to_seconds()
    }

    /// Return the underlying duration in seconds.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Convert this duration to [`Milliseconds`] using `1 s = 1000 ms`.
    ///
    /// Refuses durations large enough that `seconds * 1000.0` overflows `f32`.
    pub fn to_milliseconds(self) -> Result<Milliseconds, UnitError> {
        Milliseconds::new(self.0 * 1000.0)
    }

    /// Add two durations, refusing overflow out of the finite domain.
    pub fn checked_add(self, rhs: Self) -> Result<Self, UnitError> {
        Self::new(self.0 + rhs.0)
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for Seconds {
    type Error = UnitError;

    fn try_from(seconds: f32) -> Result<Self, Self::Error> {
        Self::new(seconds)
    }
}

impl From<Milliseconds> for Seconds {
    fn from(ms: Milliseconds) -> Self {
        ms.to_seconds()
    }
}

impl fmt::Display for Seconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} s", self.0)
    }
}

/// A non-negative duration in milliseconds (`f32`, finite, `>= 0.0`).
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
pub struct Milliseconds(f32);

impl Milliseconds {
    /// Zero duration (instantaneous).
    pub const ZERO: Self = Self(0.0);

    /// Construct a duration in milliseconds.
    ///
    /// Refuses non-finite values and values strictly below zero. Preserves the
    /// sign of `-0.0`.
    pub fn new(ms: f32) -> Result<Self, UnitError> {
        if !ms.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Milliseconds",
                value: ms,
            });
        }
        if ms < 0.0 {
            return Err(UnitError::Negative {
                unit: "Milliseconds",
                value: ms,
            });
        }
        Ok(Self(ms))
    }

    /// Return the underlying duration in milliseconds.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Convert to [`Seconds`] using `seconds = ms / 1000.0`.
    ///
    /// Infallible: dividing a finite non-negative `f32` by `1000.0` stays finite
    /// and non-negative (and preserves `-0.0`).
    pub fn to_seconds(self) -> Seconds {
        Seconds(self.0 / 1000.0)
    }

    /// Add two durations, refusing overflow out of the finite domain.
    pub fn checked_add(self, rhs: Self) -> Result<Self, UnitError> {
        Self::new(self.0 + rhs.0)
    }

    /// IEEE-754 total ordering (`-0.0 < +0.0`), suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for Milliseconds {
    type Error = UnitError;

    fn try_from(ms: f32) -> Result<Self, Self::Error> {
        Self::new(ms)
    }
}

impl TryFrom<Seconds> for Milliseconds {
    type Error = UnitError;

    fn try_from(seconds: Seconds) -> Result<Self, Self::Error> {
        seconds.to_milliseconds()
    }
}

impl fmt::Display for Milliseconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ms", self.0)
    }
}

/// A musical tempo in beats per minute (`f64`, finite, `> 0.0`, finite beat period).
///
/// Width is `f64` to match ADR-0049's tempo-map integral. Construction also
/// enforces that the beat period `60.0 / bpm` is finite, refusing small
/// positive tempos below `60.0 / f64::MAX` (including subnormals) whose
/// reciprocal would overflow to infinity.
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
pub struct Bpm(f64);

impl Bpm {
    /// Standard default musical tempo (120 BPM).
    pub const DEFAULT: Self = Self(120.0);

    /// Construct a tempo in beats per minute.
    ///
    /// Refuses non-finite values, zero (`+0.0` and `-0.0`), negative values,
    /// and small positive values below `60.0 / f64::MAX` (including subnormals)
    /// whose beat period `60.0 / bpm` overflows to infinity.
    pub fn new(bpm: f64) -> Result<Self, UnitError> {
        if !bpm.is_finite() {
            return Err(UnitError::NotFiniteF64 {
                unit: "Bpm",
                value: bpm,
            });
        }
        if bpm <= 0.0 {
            return Err(UnitError::NotPositiveF64 {
                unit: "Bpm",
                value: bpm,
            });
        }
        if !(60.0 / bpm).is_finite() {
            return Err(UnitError::NonFiniteBeatPeriod { bpm });
        }
        Ok(Self(bpm))
    }

    /// Return the underlying tempo in beats per minute.
    pub const fn as_f64(self) -> f64 {
        self.0
    }

    /// Return the duration of one beat in seconds (`60.0 / bpm`).
    ///
    /// Guaranteed finite and strictly positive by [`Self::new`].
    pub fn beat_period_seconds(self) -> f64 {
        60.0 / self.0
    }

    /// IEEE-754 total ordering, suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f64> for Bpm {
    type Error = UnitError;

    fn try_from(bpm: f64) -> Result<Self, Self::Error> {
        Self::new(bpm)
    }
}

impl fmt::Display for Bpm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} BPM", self.0)
    }
}
