//! FFT spectrum analyzer with exponential smoothing, peak hold, and A/B reference diffing.

use super::{
    AnalysisError, DecibelFloor, DisplayGain, FftPlan, FftSize, SmoothingFactor, WindowFunction,
    clean_sample,
};
use perty_core::DeviceSampleRate;

/// Configuration for [`SpectrumAnalyzer`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct SpectrumConfig {
    pub sample_rate: DeviceSampleRate,
    pub fft_size: FftSize,
    pub window: WindowFunction,
    /// Hop size in frames between FFT evaluations (`1..=fft_size`, defaults to `fft_size / 4`).
    pub hop_size: usize,
    /// Exponential temporal smoothing applied to each bin (`0.0` = instant).
    pub smoothing: SmoothingFactor,
    /// Noise floor in dBFS.
    pub floor: DecibelFloor,
    /// Display gain multiplier (converted to dB offset on output, never alters audio).
    pub gain: DisplayGain,
    /// Peak-hold decay rate in dB per second (`0.0` = infinite hold).
    pub peak_decay_db_per_sec: f32,
}

impl SpectrumConfig {
    /// Standard 2048-point Hann spectrum analyzer with 75% overlap at `sample_rate`.
    pub fn default_for(sample_rate: DeviceSampleRate) -> Self {
        Self {
            sample_rate,
            fft_size: FftSize::N2048,
            window: WindowFunction::Hann,
            hop_size: FftSize::N2048.as_usize() / 4,
            smoothing: SmoothingFactor::default(),
            floor: DecibelFloor::STANDARD,
            gain: DisplayGain::UNITY,
            peak_decay_db_per_sec: 12.0,
        }
    }

    fn validate(self) -> Result<Self, AnalysisError> {
        if self.hop_size == 0 || self.hop_size > self.fft_size.as_usize() {
            return Err(AnalysisError::InvalidSize { field: "hop_size" });
        }
        if !self.peak_decay_db_per_sec.is_finite() || self.peak_decay_db_per_sec < 0.0 {
            return Err(AnalysisError::OutOfDomain {
                field: "peak_decay_db_per_sec",
            });
        }
        Ok(self)
    }
}

/// Frozen A/B reference spectrum snapshot for overlay or delta comparison.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct SpectrumReference {
    pub sample_rate: DeviceSampleRate,
    pub fft_size: FftSize,
    pub magnitudes_db: Vec<f32>,
}

/// Streaming single-sided FFT spectrum analyzer with peak-hold and A/B reference support.
#[derive(Debug, Clone)]
#[must_use]
pub struct SpectrumAnalyzer {
    config: SpectrumConfig,
    plan: FftPlan,
    ring: Vec<f32>,
    write_pos: usize,
    filled: usize,
    since_hop: usize,
    frames_since_eval: u64,
    ordered_input: Vec<f32>,
    raw_db: Vec<f32>,
    smoothed_db: Vec<f32>,
    peak_db: Vec<f32>,
    frequencies_hz: Vec<f32>,
    updates: u64,
}

impl SpectrumAnalyzer {
    /// Prepare a spectrum analyzer with preallocated FFT buffers.
    pub fn new(config: SpectrumConfig) -> Result<Self, AnalysisError> {
        let config = config.validate()?;
        let n = config.fft_size.as_usize();
        let bins = config.fft_size.bin_count();
        let floor = config.floor.as_f32();
        let mut frequencies_hz = Vec::with_capacity(bins);
        for b in 0..bins {
            frequencies_hz.push(config.fft_size.bin_frequency_hz(config.sample_rate, b));
        }
        Ok(Self {
            plan: FftPlan::new(config.fft_size, config.window),
            ring: vec![0.0; n],
            write_pos: 0,
            filled: 0,
            since_hop: 0,
            frames_since_eval: 0,
            ordered_input: vec![0.0; n],
            raw_db: vec![floor; bins],
            smoothed_db: vec![floor; bins],
            peak_db: vec![floor; bins],
            frequencies_hz,
            updates: 0,
            config,
        })
    }

    /// Push mono samples, evaluating a new FFT whenever `hop_size` frames arrive.
    pub fn push_mono(&mut self, samples: &[f32]) {
        let n = self.ring.len();
        for &raw in samples {
            self.ring[self.write_pos] = clean_sample(raw);
            self.write_pos = (self.write_pos + 1) % n;
            self.filled = (self.filled + 1).min(n);
            self.since_hop += 1;
            self.frames_since_eval = self.frames_since_eval.saturating_add(1);
            if self.filled == n && self.since_hop >= self.config.hop_size {
                self.since_hop = 0;
                self.evaluate_current_window();
            }
        }
    }

    /// Push interleaved stereo samples, analyzing the `0.5 * (L + R)` mono sum.
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        let n = self.ring.len();
        let frames = samples.len() / 2;
        for f in 0..frames {
            let mono = 0.5 * (clean_sample(samples[f * 2]) + clean_sample(samples[f * 2 + 1]));
            self.ring[self.write_pos] = mono;
            self.write_pos = (self.write_pos + 1) % n;
            self.filled = (self.filled + 1).min(n);
            self.since_hop += 1;
            self.frames_since_eval = self.frames_since_eval.saturating_add(1);
            if self.filled == n && self.since_hop >= self.config.hop_size {
                self.since_hop = 0;
                self.evaluate_current_window();
            }
        }
    }

    /// Force an immediate FFT evaluation over the latest window (zero-padded if `< fft_size`).
    pub fn flush(&mut self) {
        if self.filled > 0 {
            self.evaluate_current_window();
        }
    }

    /// Current smoothed magnitude spectrum in dBFS (`fft_size.bin_count()` bins).
    #[must_use]
    pub fn magnitudes_db(&self) -> &[f32] {
        &self.smoothed_db
    }

    /// Current peak-hold magnitude spectrum in dBFS.
    #[must_use]
    pub fn peak_hold_db(&self) -> &[f32] {
        &self.peak_db
    }

    /// Center frequency in Hz for every bin.
    #[must_use]
    pub fn frequencies_hz(&self) -> &[f32] {
        &self.frequencies_hz
    }

    /// Number of completed FFT updates since construction or reset.
    #[must_use]
    pub const fn updates(&self) -> u64 {
        self.updates
    }

    /// Active analyzer configuration.
    pub const fn config(&self) -> SpectrumConfig {
        self.config
    }

    /// Capture an immutable A/B reference snapshot of the current smoothed spectrum.
    pub fn capture_reference(&self) -> SpectrumReference {
        SpectrumReference {
            sample_rate: self.config.sample_rate,
            fft_size: self.config.fft_size,
            magnitudes_db: self.smoothed_db.clone(),
        }
    }

    /// Compute `current - reference` in dB into `out` for A/B comparison views.
    pub fn diff_against(
        &self,
        reference: &SpectrumReference,
        out: &mut Vec<f32>,
    ) -> Result<(), AnalysisError> {
        if reference.sample_rate != self.config.sample_rate
            || reference.fft_size != self.config.fft_size
            || reference.magnitudes_db.len() != self.smoothed_db.len()
        {
            return Err(AnalysisError::Incompatible {
                what: "spectrum reference",
            });
        }
        out.clear();
        out.reserve(self.smoothed_db.len());
        for (&cur, &ref_db) in self.smoothed_db.iter().zip(&reference.magnitudes_db) {
            out.push(cur - ref_db);
        }
        Ok(())
    }

    /// Reset peak-hold curve to the current smoothed spectrum.
    pub fn reset_peaks(&mut self) {
        self.peak_db.copy_from_slice(&self.smoothed_db);
    }

    /// Reset all buffers and history to floor.
    pub fn reset(&mut self) {
        let floor = self.config.floor.as_f32();
        self.ring.fill(0.0);
        self.write_pos = 0;
        self.filled = 0;
        self.since_hop = 0;
        self.frames_since_eval = 0;
        self.raw_db.fill(floor);
        self.smoothed_db.fill(floor);
        self.peak_db.fill(floor);
        self.updates = 0;
    }

    #[allow(clippy::cast_precision_loss)]
    fn evaluate_current_window(&mut self) {
        let n = self.ring.len();
        self.ordered_input.fill(0.0);
        let count = self.filled;
        let start = (self.write_pos + n - count) % n;
        let pad = n - count;
        for i in 0..count {
            self.ordered_input[pad + i] = self.ring[(start + i) % n];
        }

        self.plan.forward_magnitude_db_scaled(
            &self.ordered_input,
            self.config.gain,
            self.config.floor,
            &mut self.raw_db,
        );

        let floor = self.config.floor.as_f32();
        let alpha = self.config.smoothing.as_f32();
        let elapsed_seconds =
            self.frames_since_eval as f32 / self.config.sample_rate.as_u32() as f32;
        self.frames_since_eval = 0;
        let peak_drop = self.config.peak_decay_db_per_sec * elapsed_seconds;

        for i in 0..self.raw_db.len() {
            let measured = self.raw_db[i].max(floor);
            let smoothed = if self.updates == 0 {
                measured
            } else {
                alpha * self.smoothed_db[i] + (1.0 - alpha) * measured
            };
            self.smoothed_db[i] = smoothed;
            let decayed_peak = (self.peak_db[i] - peak_drop).max(floor);
            self.peak_db[i] = decayed_peak.max(smoothed);
        }
        self.updates = self.updates.saturating_add(1);
    }
}
