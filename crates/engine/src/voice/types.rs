//! Counts of the voice modules and the formant tables.

use crate::diagnostics::OscillatorUnisonError;

/// Shared formant frequencies, bandwidths and gains for synthesized vowels (A, E, I, O, U).
pub(crate) mod formant {
    pub(crate) const NUM_VOWELS: usize = 5;
    pub(crate) const NUM_BANDS: usize = 4;

    pub(crate) const FORMANT_FREQ: [[f32; NUM_BANDS]; NUM_VOWELS] = [
        [800.0, 1150.0, 2900.0, 3400.0],
        [350.0, 2000.0, 2800.0, 3600.0],
        [270.0, 2140.0, 3200.0, 3700.0],
        [450.0, 800.0, 2830.0, 3400.0],
        [325.0, 700.0, 2530.0, 3300.0],
    ];

    pub(crate) const FORMANT_BW: [[f32; NUM_BANDS]; NUM_VOWELS] = [
        [80.0, 90.0, 120.0, 180.0],
        [60.0, 100.0, 120.0, 180.0],
        [60.0, 90.0, 100.0, 160.0],
        [70.0, 80.0, 100.0, 180.0],
        [50.0, 60.0, 170.0, 200.0],
    ];

    pub(crate) const FORMANT_GAIN: [[f32; NUM_BANDS]; NUM_VOWELS] = [
        [1.0, 0.5, 0.25, 0.15],
        [1.0, 0.5, 0.2, 0.15],
        [1.0, 0.35, 0.15, 0.13],
        [1.0, 0.35, 0.2, 0.13],
        [1.0, 0.3, 0.15, 0.1],
    ];
}

/// Number of steps or register bits in generative voice modules.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct StepCount(u8);

impl From<u8> for StepCount {
    fn from(count: u8) -> Self {
        Self(count)
    }
}

impl StepCount {
    /// Zero steps.
    pub const ZERO: Self = Self(0);

    /// Construct a step count.
    #[inline]
    pub const fn new(count: u8) -> Self {
        Self(count)
    }

    /// Raw count as `u8`.
    #[inline]
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Raw count as `usize`.
    #[inline]
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }

    /// Raw count as `f32`.
    #[inline]
    #[must_use]
    pub const fn as_f32(self) -> f32 {
        self.0 as f32
    }
}

/// Number of steps in the SID per-frame waveform-mask sequence.
pub const SID_SEQ_STEPS: usize = 16;

/// Maximum number of intra-voice unison oscillators supported by `Oscillator`.
pub const MAX_OSCILLATOR_UNISON: u8 = 7;

/// Validated intra-voice unison voice count for `Oscillator` (`1..=7`).
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OscillatorUnisonCount(u8);

impl OscillatorUnisonCount {
    /// Single-voice oscillator (unison disabled).
    pub const ONE: Self = Self(1);
    /// Maximum supported unison voice count.
    pub const MAX: Self = Self(MAX_OSCILLATOR_UNISON);

    /// Construct a validated unison voice count in `1..=7`.
    pub fn new(count: u8) -> Result<Self, OscillatorUnisonError> {
        if (1..=MAX_OSCILLATOR_UNISON).contains(&count) {
            Ok(Self(count))
        } else {
            Err(OscillatorUnisonError {
                value: u32::from(count),
            })
        }
    }

    /// Raw voice count as `u8`.
    #[inline]
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Raw voice count as `usize`.
    #[inline]
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

impl Default for OscillatorUnisonCount {
    fn default() -> Self {
        Self::ONE
    }
}

impl TryFrom<u32> for OscillatorUnisonCount {
    type Error = OscillatorUnisonError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        u8::try_from(value)
            .ok()
            .and_then(|count| Self::new(count).ok())
            .ok_or(OscillatorUnisonError { value })
    }
}
