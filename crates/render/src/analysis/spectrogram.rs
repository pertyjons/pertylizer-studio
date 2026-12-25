//! Streaming STFT spectrogram / waterfall 2D history analyzer with incremental slice tracking.

use super::{AnalysisError, DecibelFloor, FftPlan, FftSize, WindowFunction, clean_sample};
use perty_core::DeviceSampleRate;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SPECTROGRAM_ID: AtomicU64 = AtomicU64::new(1);

/// Configuration for [`SpectrogramAnalyzer`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct SpectrogramConfig {
    pub sample_rate: DeviceSampleRate,
    pub fft_size: FftSize,
    pub hop_size: usize,
    pub window: WindowFunction,
    /// Number of retained time slices in the scrolling history ring.
    pub history_slices: usize,
    /// Minimum dBFS mapped to `0.0` normalized intensity.
    pub floor: DecibelFloor,
    /// Maximum dBFS mapped to `1.0` normalized intensity (e.g. `0.0 dBFS`).
    pub ceiling_db: f32,
}

impl SpectrogramConfig {
    /// Default 1024-point Hann spectrogram with 256-frame hop and 256 time slices.
    pub fn default_for(sample_rate: DeviceSampleRate) -> Self {
        Self {
            sample_rate,
            fft_size: FftSize::N1024,
            hop_size: 256,
            window: WindowFunction::Hann,
            history_slices: 256,
            floor: DecibelFloor::STANDARD,
            ceiling_db: 0.0,
        }
    }

    fn validate(self) -> Result<Self, AnalysisError> {
        if self.hop_size == 0 || self.hop_size > self.fft_size.as_usize() {
            return Err(AnalysisError::InvalidSize { field: "hop_size" });
        }
        if self.history_slices == 0 || self.history_slices > 4096 {
            return Err(AnalysisError::InvalidSize {
                field: "history_slices",
            });
        }
        if !self.ceiling_db.is_finite() || self.ceiling_db <= self.floor.as_f32() {
            return Err(AnalysisError::OutOfDomain {
                field: "ceiling_db",
            });
        }
        Ok(self)
    }
}

/// Borrowed view of one STFT time slice (`bin_count` bins).
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct SpectrogramSlice<'a> {
    /// Monotonic slice index.
    pub index: u64,
    /// Raw dBFS magnitude per bin.
    pub magnitudes_db: &'a [f32],
    /// Normalized `[0.0, 1.0]` intensity per bin for heatmap rendering.
    pub normalized: &'a [f32],
}

/// Streaming STFT spectrogram retaining a fixed ring of 2D time × frequency slices.
#[derive(Debug)]
#[must_use]
pub struct SpectrogramAnalyzer {
    config: SpectrogramConfig,
    plan: FftPlan,
    input_ring: Vec<f32>,
    input_write: usize,
    input_filled: usize,
    since_hop: usize,
    ordered_input: Vec<f32>,
    /// Flat `[history_slices * bin_count]` dB storage.
    slices_db: Vec<f32>,
    /// Flat `[history_slices * bin_count]` normalized `[0.0, 1.0]` storage.
    slices_norm: Vec<f32>,
    slices_written: u64,
    reset_epoch: u64,
    instance_id: u64,
}

impl Clone for SpectrogramAnalyzer {
    fn clone(&self) -> Self {
        Self {
            config: self.config,
            plan: self.plan.clone(),
            input_ring: self.input_ring.clone(),
            input_write: self.input_write,
            input_filled: self.input_filled,
            since_hop: self.since_hop,
            ordered_input: self.ordered_input.clone(),
            slices_db: self.slices_db.clone(),
            slices_norm: self.slices_norm.clone(),
            slices_written: self.slices_written,
            reset_epoch: self.reset_epoch,
            instance_id: NEXT_SPECTROGRAM_ID.fetch_add(1, Ordering::Relaxed),
        }
    }
}

impl SpectrogramAnalyzer {
    /// Construct a spectrogram analyzer with preallocated ring buffers.
    pub fn new(config: SpectrogramConfig) -> Result<Self, AnalysisError> {
        let config = config.validate()?;
        let n = config.fft_size.as_usize();
        let bins = config.fft_size.bin_count();
        let total = config
            .history_slices
            .checked_mul(bins)
            .ok_or(AnalysisError::InvalidSize {
                field: "history_slices",
            })?;
        Ok(Self {
            plan: FftPlan::new(config.fft_size, config.window),
            input_ring: vec![0.0; n],
            input_write: 0,
            input_filled: 0,
            since_hop: 0,
            ordered_input: vec![0.0; n],
            slices_db: vec![config.floor.as_f32(); total],
            slices_norm: vec![0.0; total],
            slices_written: 0,
            reset_epoch: 0,
            instance_id: NEXT_SPECTROGRAM_ID.fetch_add(1, Ordering::Relaxed),
            config,
        })
    }

    /// Push mono samples, emitting one new spectrogram slice every `hop_size` frames.
    pub fn push_mono(&mut self, samples: &[f32]) {
        let n = self.input_ring.len();
        for &raw in samples {
            self.input_ring[self.input_write] = clean_sample(raw);
            self.input_write = (self.input_write + 1) % n;
            self.input_filled = (self.input_filled + 1).min(n);
            self.since_hop += 1;
            if self.input_filled == n && self.since_hop >= self.config.hop_size {
                self.since_hop = 0;
                self.push_slice();
            }
        }
    }

    /// Push interleaved stereo samples (`0.5 * (L + R)` mono sum).
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        let n = self.input_ring.len();
        let frames = samples.len() / 2;
        for f in 0..frames {
            let mono = 0.5 * (clean_sample(samples[f * 2]) + clean_sample(samples[f * 2 + 1]));
            self.input_ring[self.input_write] = mono;
            self.input_write = (self.input_write + 1) % n;
            self.input_filled = (self.input_filled + 1).min(n);
            self.since_hop += 1;
            if self.input_filled == n && self.since_hop >= self.config.hop_size {
                self.since_hop = 0;
                self.push_slice();
            }
        }
    }

    /// Total number of slices produced since construction or reset (acts as revision counter).
    #[must_use]
    pub const fn slices_written(&self) -> u64 {
        self.slices_written
    }

    /// Monotonic counter incremented on every [`Self::reset`] so downstream renderers can
    /// invalidate cached heatmap textures even when `slices_written` resets to `0`.
    #[must_use]
    pub const fn reset_epoch(&self) -> u64 {
        self.reset_epoch
    }

    /// Unique runtime identity of this analyzer instance so switching a view between two
    /// different taps or analyzers invalidates cached heatmap textures.
    #[must_use]
    pub const fn instance_id(&self) -> u64 {
        self.instance_id
    }

    /// Number of currently retained slices (`<= history_slices`).
    #[must_use]
    pub fn retained_slices(&self) -> usize {
        usize::try_from(self.slices_written).map_or(self.config.history_slices, |n| {
            n.min(self.config.history_slices)
        })
    }

    /// Number of frequency bins per slice.
    #[must_use]
    pub const fn bin_count(&self) -> usize {
        self.config.fft_size.bin_count()
    }

    /// Active spectrogram configuration.
    pub const fn config(&self) -> SpectrogramConfig {
        self.config
    }

    /// Access retained slice at chronological offset `0..self.retained_slices()` (`0` = oldest).
    #[must_use]
    pub fn slice(&self, chronological_index: usize) -> Option<SpectrogramSlice<'_>> {
        let retained = self.retained_slices();
        if chronological_index >= retained {
            return None;
        }
        let oldest_seq = self.slices_written - retained as u64;
        let seq = oldest_seq + chronological_index as u64;
        let ring_idx = usize::try_from(seq % self.config.history_slices as u64).ok()?;
        let bins = self.bin_count();
        let base = ring_idx * bins;
        Some(SpectrogramSlice {
            index: seq,
            magnitudes_db: &self.slices_db[base..base + bins],
            normalized: &self.slices_norm[base..base + bins],
        })
    }

    /// Iterate only slices produced strictly after `last_seen_written` for incremental uploads.
    pub fn slices_since(
        &self,
        last_seen_written: u64,
    ) -> impl Iterator<Item = SpectrogramSlice<'_>> {
        let retained = self.retained_slices();
        let oldest_seq = self.slices_written - retained as u64;
        let first_needed = last_seen_written.max(oldest_seq);
        let skip = usize::try_from(first_needed.saturating_sub(oldest_seq)).unwrap_or(retained);
        (skip..retained).filter_map(move |i| self.slice(i))
    }

    /// Reset all spectrogram history to floor.
    pub fn reset(&mut self) {
        self.input_ring.fill(0.0);
        self.input_write = 0;
        self.input_filled = 0;
        self.since_hop = 0;
        self.slices_db.fill(self.config.floor.as_f32());
        self.slices_norm.fill(0.0);
        self.slices_written = 0;
        self.reset_epoch = self.reset_epoch.saturating_add(1);
    }

    fn push_slice(&mut self) {
        let n = self.input_ring.len();
        let start = self.input_write;
        for i in 0..n {
            self.ordered_input[i] = self.input_ring[(start + i) % n];
        }
        let bins = self.bin_count();
        let ring_idx =
            usize::try_from(self.slices_written % self.config.history_slices as u64).unwrap_or(0);
        let base = ring_idx * bins;
        let db_slice = &mut self.slices_db[base..base + bins];
        self.plan
            .forward_magnitude_db(&self.ordered_input, self.config.floor, db_slice);

        let floor = self.config.floor.as_f32();
        let inv_span = 1.0 / (self.config.ceiling_db - floor);
        let norm_slice = &mut self.slices_norm[base..base + bins];
        for (dst, &db) in norm_slice.iter_mut().zip(db_slice.iter()) {
            *dst = ((db - floor) * inv_span).clamp(0.0, 1.0);
        }
        self.slices_written = self.slices_written.saturating_add(1);
    }
}
