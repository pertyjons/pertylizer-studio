//! Frequency and sample-rate unit types.

use std::cmp::Ordering;
use std::fmt;
use std::ops::Neg;

use crate::error::UnitError;
use crate::time::Seconds;

/// A frequency in hertz (`f32`, finite, signed).
///
/// Negative frequencies are legal at the unit layer (for example, reversed
/// oscillator phase or downward frequency shift). Strictly positive subdomains
/// such as a filter corner frequency stay in their owning crate.
///
/// # Equality and ordering
///
/// - [`PartialEq`] and [`PartialOrd`] use IEEE-754 numeric comparison
///   (`-0.0 == +0.0`); because non-finite values cannot be constructed,
///   `partial_cmp` always returns `Some`.
/// - [`Self::total_cmp`] provides IEEE-754 total ordering (`-0.0 < +0.0`) for
///   deterministic sorting.
/// - The exact bit pattern given to [`Self::new`] is preserved, including the
///   sign of `-0.0`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct Hertz(f32);

impl Hertz {
    /// Zero hertz.
    pub const ZERO: Self = Self(0.0);

    /// One cycle per second.
    pub const ONE: Self = Self(1.0);

    /// Concert A (440 Hz).
    pub const A4: Self = Self(440.0);

    /// Construct a frequency in hertz.
    ///
    /// Refuses `NaN` and both infinities. Preserves the sign of `-0.0`.
    pub fn new(hz: f32) -> Result<Self, UnitError> {
        if !hz.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "Hertz",
                value: hz,
            });
        }
        Ok(Self(hz))
    }

    /// Return the underlying value in hertz.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Add two frequencies, refusing overflow out of the finite domain.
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

impl TryFrom<f32> for Hertz {
    type Error = UnitError;

    fn try_from(hz: f32) -> Result<Self, Self::Error> {
        Self::new(hz)
    }
}

impl Neg for Hertz {
    type Output = Self;

    fn neg(self) -> Self::Output {
        // Negating a finite IEEE-754 float only flips its sign bit and is always finite.
        Self(-self.0)
    }
}

impl fmt::Display for Hertz {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} Hz", self.0)
    }
}

/// A DSP stream sample rate in hertz (`f32`, finite, strictly positive).
///
/// Distinct from [`Hertz`]: a sample rate bounds a discrete-time stream and
/// cannot be zero or negative.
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
pub struct SampleRate(f32);

impl SampleRate {
    /// CD audio rate (44.1 kHz).
    pub const CD_QUALITY: Self = Self(44_100.0);

    /// DVD / standard digital audio rate (48 kHz).
    pub const DVD_QUALITY: Self = Self(48_000.0);

    /// High-resolution audio rate (96 kHz).
    pub const HIGH_RES: Self = Self(96_000.0);

    /// Engine-wide sample-rate ceiling (192 kHz, kept in sync with
    /// [`DeviceSampleRate::MAX_SUPPORTED`]).
    pub const MAX_SUPPORTED: Self = Self(192_000.0);

    /// Construct a sample rate in hertz.
    ///
    /// Refuses non-finite values, zero (`+0.0` and `-0.0`), and negative values.
    pub fn new(hz: f32) -> Result<Self, UnitError> {
        if !hz.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "SampleRate",
                value: hz,
            });
        }
        if hz <= 0.0 {
            return Err(UnitError::NotPositive {
                unit: "SampleRate",
                value: hz,
            });
        }
        Ok(Self(hz))
    }

    /// Return the underlying rate in hertz.
    pub const fn as_f32(self) -> f32 {
        self.0
    }

    /// Return the Nyquist frequency (`sample_rate / 2`).
    ///
    /// Infallible: halving any finite positive `f32` remains finite (down to
    /// `+0.0` for the smallest subnormal).
    pub fn nyquist(self) -> Hertz {
        Hertz(self.0 * 0.5)
    }

    /// Return the sample period (`1.0 / sample_rate`) in seconds.
    ///
    /// Refuses extreme subnormal rates whose reciprocal overflows `f32`.
    pub fn period(self) -> Result<Seconds, UnitError> {
        Seconds::new(1.0 / self.0)
    }

    /// IEEE-754 total ordering, suitable for deterministic sorting.
    #[must_use]
    pub fn total_cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl TryFrom<f32> for SampleRate {
    type Error = UnitError;

    fn try_from(hz: f32) -> Result<Self, Self::Error> {
        Self::new(hz)
    }
}

impl fmt::Display for SampleRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} Hz", self.0)
    }
}

/// An integer device or asset sample rate in hertz (`u32`, strictly positive).
///
/// Represents hardware or audio-file sample rates as exact integer hertz.
/// Any positive `u32` is valid at the unit layer; engine-specific rate bounds
/// such as `[8_000, MAX_SUPPORTED]` are enforced by the engine layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct DeviceSampleRate(u32);

impl DeviceSampleRate {
    /// CD audio rate (44 100 Hz).
    pub const CD_QUALITY: Self = Self(44_100);

    /// DVD / standard digital audio rate (48 000 Hz).
    pub const DVD_QUALITY: Self = Self(48_000);

    /// Studio high-resolution rate (96 000 Hz).
    pub const STUDIO_QUALITY: Self = Self(96_000);

    /// Engine-wide sample-rate ceiling (192 000 Hz).
    pub const MAX_SUPPORTED: Self = Self(192_000);

    /// Construct a device sample rate in integer hertz.
    ///
    /// Refuses zero.
    pub const fn new(hz: u32) -> Result<Self, UnitError> {
        if hz == 0 {
            return Err(UnitError::ZeroInteger {
                unit: "DeviceSampleRate",
            });
        }
        Ok(Self(hz))
    }

    /// Return the exact rate in integer hertz.
    pub const fn as_u32(self) -> u32 {
        self.0
    }

    /// Return the rate as `f32`.
    ///
    /// Exact for every rate up to `2^24` Hz (`16_777_216` Hz, well above
    /// [`Self::MAX_SUPPORTED`]); higher integer rates round to the nearest `f32`.
    pub const fn as_f32(self) -> f32 {
        self.0 as f32
    }

    /// Return the exact rate as `f64` (every `u32` is exactly representable in `f64`).
    pub const fn as_f64(self) -> f64 {
        self.0 as f64
    }

    /// Convert to a floating-point [`SampleRate`].
    ///
    /// Infallible: every positive `u32` converts to a finite positive `f32`
    /// (exact up to `2^24` Hz).
    pub const fn to_sample_rate(self) -> SampleRate {
        SampleRate(self.0 as f32)
    }
}

impl TryFrom<u32> for DeviceSampleRate {
    type Error = UnitError;

    fn try_from(hz: u32) -> Result<Self, Self::Error> {
        Self::new(hz)
    }
}

impl From<DeviceSampleRate> for u32 {
    fn from(rate: DeviceSampleRate) -> Self {
        rate.0
    }
}

impl fmt::Display for DeviceSampleRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} Hz", self.0)
    }
}
