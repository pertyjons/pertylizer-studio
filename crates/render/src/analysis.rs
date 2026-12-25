//! Off-thread audio analyzers consuming raw observation taps or PCM buffers (`ADR-0027` clause 5).
//!
//! Every analyzer runs strictly outside the audio thread, accepts mono or interleaved stereo
//! samples from [`perty_engine::observe::TelemetryConsumer`] or offline renders, and
//! produces deterministic, finite analysis frames suitable for headless inspection, CLI/MCP
//! reporting, or the renderer-agnostic 2D visualization runtime in [`crate::viz`].

pub mod fft;
pub mod level;
pub mod oscilloscope;
pub mod spectrogram;
pub mod spectrum;
pub mod tuner;
pub mod vectorscope;
pub mod waveform;

pub use fft::{FftPlan, FftSize, WindowFunction};
pub use level::{LevelMeterAnalyzer, LevelMeterConfig, LevelReading};
pub use oscilloscope::{OscilloscopeAnalyzer, OscilloscopeConfig, OscilloscopeFrame, TriggerMode};
pub use spectrogram::{SpectrogramAnalyzer, SpectrogramConfig, SpectrogramSlice};
pub use spectrum::{SpectrumAnalyzer, SpectrumConfig, SpectrumReference};
pub use tuner::{PitchEstimate, TunerAnalyzer, TunerConfig};
pub use vectorscope::{StereoMetrics, VectorscopeAnalyzer, VectorscopeConfig, VectorscopePoint};
pub use waveform::{WaveformBucket, WaveformMipmap, WaveformOverview};

use thiserror::Error;

/// Validation error returned when constructing an analyzer or domain parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AnalysisError {
    /// Sample rate must be finite and strictly positive.
    #[error("invalid sample rate")]
    InvalidSampleRate,
    /// Numeric parameter is non-finite or outside its valid domain.
    #[error("parameter {field} is out of domain")]
    OutOfDomain { field: &'static str },
    /// Window, hop, or capacity count must be positive and within bounds.
    #[error("invalid size for {field}")]
    InvalidSize { field: &'static str },
    /// Buffer lengths or sample rates do not match between compared references.
    #[error("incompatible {what} for comparison")]
    Incompatible { what: &'static str },
}

/// Validated negative dBFS floor (e.g. `-120.0 dB` or `-96.0 dB`).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct DecibelFloor(f32);

impl DecibelFloor {
    /// Standard `-120.0 dBFS` noise floor.
    pub const STANDARD: Self = Self(-120.0);

    /// Validate a strictly negative finite floor in `[-200.0, -6.0] dBFS`.
    pub fn new(db: f32) -> Result<Self, AnalysisError> {
        if !db.is_finite() || !(-200.0..=-6.0).contains(&db) {
            return Err(AnalysisError::OutOfDomain { field: "floor_db" });
        }
        Ok(Self(db))
    }

    /// Floor value in dBFS.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl Default for DecibelFloor {
    fn default() -> Self {
        Self::STANDARD
    }
}

/// Validated exponential smoothing coefficient in `[0.0, 0.9999]`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct SmoothingFactor(f32);

impl SmoothingFactor {
    /// No smoothing (`0.0`).
    pub const NONE: Self = Self(0.0);

    /// Construct a validated smoothing factor in `[0.0, 0.9999]`.
    pub fn new(value: f32) -> Result<Self, AnalysisError> {
        if !value.is_finite() || !(0.0..=0.9999).contains(&value) {
            return Err(AnalysisError::OutOfDomain { field: "smoothing" });
        }
        Ok(Self(value))
    }

    /// Raw smoothing factor.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl Default for SmoothingFactor {
    fn default() -> Self {
        Self(0.65)
    }
}

/// Validated bipolar oscilloscope trigger level in `[-1.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct TriggerLevel(f32);

impl TriggerLevel {
    /// Zero-crossing trigger (`0.0`).
    pub const ZERO: Self = Self(0.0);

    /// Construct a validated trigger threshold in `[-1.0, 1.0]`.
    pub fn new(level: f32) -> Result<Self, AnalysisError> {
        if !level.is_finite() || !(-1.0..=1.0).contains(&level) {
            return Err(AnalysisError::OutOfDomain {
                field: "trigger_level",
            });
        }
        Ok(Self(level))
    }

    /// Convert a persisted normalized `[0.0, 1.0]` trigger (`0.5` = zero crossing) into bipolar.
    pub fn from_unit(unit: f32) -> Result<Self, AnalysisError> {
        if !unit.is_finite() || !(0.0..=1.0).contains(&unit) {
            return Err(AnalysisError::OutOfDomain {
                field: "trigger_level",
            });
        }
        Self::new(unit * 2.0 - 1.0)
    }

    /// Bipolar trigger threshold.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl Default for TriggerLevel {
    fn default() -> Self {
        Self::ZERO
    }
}

/// Validated positive display/analysis gain factor.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[must_use]
pub struct DisplayGain(f32);

impl DisplayGain {
    /// Unity display gain (`1.0`).
    pub const UNITY: Self = Self(1.0);

    /// Validate a strictly positive finite gain factor in `[0.01, 100.0]`.
    pub fn new(gain: f32) -> Result<Self, AnalysisError> {
        if !gain.is_finite() || !(0.01..=100.0).contains(&gain) {
            return Err(AnalysisError::OutOfDomain { field: "gain" });
        }
        Ok(Self(gain))
    }

    /// Linear display gain multiplier.
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl Default for DisplayGain {
    fn default() -> Self {
        Self::UNITY
    }
}

/// Convert a linear amplitude magnitude to dBFS clamped to `floor`.
#[must_use]
pub fn linear_to_db(linear: f32, floor: DecibelFloor) -> f32 {
    if !linear.is_finite() || linear <= 0.0 {
        return floor.as_f32();
    }
    let db = 20.0 * linear.log10();
    if !db.is_finite() {
        floor.as_f32()
    } else {
        db.max(floor.as_f32())
    }
}

/// Sanitize an incoming audio sample, replacing non-finite values with `0.0`.
#[inline]
pub(crate) fn clean_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}
