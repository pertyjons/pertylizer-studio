//! Stereo Peak, Peak-Hold, RMS, 4× True Peak (ITU-R BS.1770-4 Annex 2), and K-weighted
//! Momentary / Short-Term / Integrated LUFS loudness metering.
mod filters;
mod loudness;
use filters::{Biquad64, TruePeakDetector};
use loudness::lufs_histogram_bin;

use super::{AnalysisError, DecibelFloor, clean_sample, linear_to_db};
use perty_core::units::{DeviceSampleRate, Seconds};
use std::f64::consts::PI;

/// Configuration for [`LevelMeterAnalyzer`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LevelMeterConfig {
    pub sample_rate: DeviceSampleRate,
    /// Peak-hold duration (`Seconds::ZERO` = no hold, up to `30 s`).
    pub peak_hold: Seconds,
    /// Peak-hold fallback decay in dB per second after hold expires.
    pub peak_decay_db_per_sec: f32,
    /// RMS integration window (`0.005 s..=10.0 s`, default `0.3 s`).
    pub rms_window: Seconds,
    /// Noise floor in dBFS.
    pub floor: DecibelFloor,
    /// Clip threshold in linear amplitude (default `1.0` = `0.0 dBFS`).
    pub clip_threshold: f32,
}

impl LevelMeterConfig {
    /// Standard mastering/mixer meter configuration at `sample_rate`.
    pub fn default_for(sample_rate: DeviceSampleRate) -> Self {
        Self {
            sample_rate,
            peak_hold: Seconds::new(1.5).unwrap_or(Seconds::ONE),
            peak_decay_db_per_sec: 18.0,
            rms_window: Seconds::new(0.3).unwrap_or(Seconds::ONE),
            floor: DecibelFloor::STANDARD,
            clip_threshold: 1.0,
        }
    }

    fn validate(self) -> Result<Self, AnalysisError> {
        let peak_hold_s = self.peak_hold.as_f32();
        let rms_window_s = self.rms_window.as_f32();
        if !(0.0..=30.0).contains(&peak_hold_s) {
            return Err(AnalysisError::OutOfDomain { field: "peak_hold" });
        }
        if !self.peak_decay_db_per_sec.is_finite() || self.peak_decay_db_per_sec < 0.0 {
            return Err(AnalysisError::OutOfDomain {
                field: "peak_decay_db_per_sec",
            });
        }
        if !(0.005..=10.0).contains(&rms_window_s) {
            return Err(AnalysisError::OutOfDomain {
                field: "rms_window",
            });
        }
        if !self.clip_threshold.is_finite() || self.clip_threshold <= 0.0 {
            return Err(AnalysisError::OutOfDomain {
                field: "clip_threshold",
            });
        }
        Ok(self)
    }
}

/// Complete stereo level and ITU-R BS.1770 loudness snapshot.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LevelReading {
    /// Instantaneous window sample peak `[L, R]` (linear amplitude).
    pub peak_linear: [f32; 2],
    /// Instantaneous window sample peak `[L, R]` in dBFS.
    pub peak_db: [f32; 2],
    /// Held peak `[L, R]` in dBFS.
    pub peak_hold_db: [f32; 2],
    /// Sliding-window RMS `[L, R]` in dBFS.
    pub rms_db: [f32; 2],
    /// 4× oversampled true peak `[L, R]` in dBTP.
    pub true_peak_db: [f32; 2],
    /// Momentary loudness (400 ms K-weighted window) in LUFS.
    pub momentary_lufs: f32,
    /// Short-term loudness (3.0 s K-weighted window) in LUFS.
    pub short_term_lufs: f32,
    /// Two-stage gated integrated loudness (`-70 LKFS` / `-10 LU`) in LUFS.
    pub integrated_lufs: f32,
    /// Whether each channel has clipped since construction or reset.
    pub clipped: [bool; 2],
    /// Total clipped sample count per channel since construction or reset.
    pub clip_count: [u64; 2],
}

/// 4× polyphase windowed-sinc FIR interpolator for ITU-R BS.1770-4 True Peak detection.
/// 4 phases × 12 taps (48-tap prototype lowpass at Nyquist/4, Hann-windowed).
const TRUE_PEAK_TAPS: usize = 12;

/// Streaming stereo level, true-peak, and BS.1770 LUFS loudness meter.
#[derive(Debug, Clone)]
#[must_use]
pub struct LevelMeterAnalyzer {
    config: LevelMeterConfig,
    // Peak & hold state (updated per-sample so timing is independent of caller chunk size).
    block_peak: [f32; 2],
    block_true_peak: [f32; 2],
    peak_hold_linear: [f32; 2],
    peak_hold_frames_left: [u64; 2],
    peak_hold_duration_frames: u64,
    peak_decay_mult_per_frame: f32,
    clipped: [bool; 2],
    clip_count: [u64; 2],
    // Sliding RMS rings.
    rms_ring: [Vec<f64>; 2],
    rms_sum: [f64; 2],
    rms_pos: usize,
    rms_filled: usize,
    // True peak detectors.
    tp: [TruePeakDetector; 2],
    // BS.1770 K-weighting & 100 ms block loudness gating.
    k_shelf: [Biquad64; 2],
    k_hp: [Biquad64; 2],
    hop_100ms_frames: usize,
    hop_accum: f64,
    hop_count: usize,
    /// Ring of last 30 × 100ms mean-square energies (3.0s short-term; last 4 = 400ms momentary).
    lufs_blocks_3s: [f64; 30],
    lufs_block_pos: usize,
    lufs_blocks_seen: usize,
    /// Fixed-size 0.1 LU energy histogram over `[-70.0, +10.0] LUFS` (800 bins) for
    /// unbounded-duration BS.1770-4 integrated loudness gating in constant memory (~13 KB).
    gated_bin_counts: Box<[u64; LUFS_HISTOGRAM_BINS]>,
    gated_bin_energies: Box<[f64; LUFS_HISTOGRAM_BINS]>,
    gated_total_count: u64,
    gated_total_energy: f64,
    // Latest reading cache.
    reading: LevelReading,
}

const LUFS_OFFSET: f64 = -0.691;
const ABSOLUTE_GATE_LUFS: f64 = -70.0;
const LUFS_HISTOGRAM_MAX: f64 = 10.0;
const LUFS_HISTOGRAM_STEP: f64 = 0.1;
const LUFS_HISTOGRAM_BINS: usize = 800;

impl LevelMeterAnalyzer {
    /// Prepare a stereo level/loudness meter for `config`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn new(config: LevelMeterConfig) -> Result<Self, AnalysisError> {
        let config = config.validate()?;
        let fs = f64::from(config.sample_rate.as_u32());
        let rms_frames = ((fs * f64::from(config.rms_window.as_f32())).round() as usize).max(1);
        let hop_100ms_frames = ((fs * 0.1).round() as usize).max(1);
        let peak_hold_duration_frames = (fs * f64::from(config.peak_hold.as_f32())).round() as u64;
        let peak_decay_mult_per_frame =
            10.0_f64.powf(-f64::from(config.peak_decay_db_per_sec) / (20.0 * fs)) as f32;
        let floor = config.floor.as_f32();

        let reading = LevelReading {
            peak_linear: [0.0; 2],
            peak_db: [floor; 2],
            peak_hold_db: [floor; 2],
            rms_db: [floor; 2],
            true_peak_db: [floor; 2],
            momentary_lufs: floor,
            short_term_lufs: floor,
            integrated_lufs: floor,
            clipped: [false; 2],
            clip_count: [0; 2],
        };

        Ok(Self {
            config,
            block_peak: [0.0; 2],
            block_true_peak: [0.0; 2],
            peak_hold_linear: [0.0; 2],
            peak_hold_frames_left: [0; 2],
            peak_hold_duration_frames,
            peak_decay_mult_per_frame,
            clipped: [false; 2],
            clip_count: [0; 2],
            rms_ring: [vec![0.0; rms_frames], vec![0.0; rms_frames]],
            rms_sum: [0.0; 2],
            rms_pos: 0,
            rms_filled: 0,
            tp: [TruePeakDetector::new(), TruePeakDetector::new()],
            k_shelf: [Biquad64::k_weight_shelf(fs), Biquad64::k_weight_shelf(fs)],
            k_hp: [
                Biquad64::k_weight_highpass(fs),
                Biquad64::k_weight_highpass(fs),
            ],
            hop_100ms_frames,
            hop_accum: 0.0,
            hop_count: 0,
            lufs_blocks_3s: [0.0; 30],
            lufs_block_pos: 0,
            lufs_blocks_seen: 0,
            gated_bin_counts: Box::new([0; LUFS_HISTOGRAM_BINS]),
            gated_bin_energies: Box::new([0.0; LUFS_HISTOGRAM_BINS]),
            gated_total_count: 0,
            gated_total_energy: 0.0,
            reading,
        })
    }

    /// Push mono samples (duplicated equally to L and R for metering).
    pub fn push_mono(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        self.block_peak = [0.0; 2];
        self.block_true_peak = [0.0; 2];
        for &raw in samples {
            let s = clean_sample(raw);
            self.process_frame(s, s);
        }
        self.finalize_block();
    }

    /// Push interleaved stereo `[L0, R0, L1, R1, ...]` samples.
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        let frames = samples.len() / 2;
        if frames == 0 {
            return;
        }
        self.block_peak = [0.0; 2];
        self.block_true_peak = [0.0; 2];
        for f in 0..frames {
            let l = clean_sample(samples[f * 2]);
            let r = clean_sample(samples[f * 2 + 1]);
            self.process_frame(l, r);
        }
        self.finalize_block();
    }

    /// Current level and loudness snapshot.
    pub const fn reading(&self) -> LevelReading {
        self.reading
    }

    /// Clear clip flags and peak-hold indicators without resetting loudness integration.
    pub fn clear_peaks_and_clips(&mut self) {
        let floor = self.config.floor.as_f32();
        self.peak_hold_linear = [0.0; 2];
        self.peak_hold_frames_left = [0; 2];
        self.clipped = [false; 2];
        self.clip_count = [0; 2];
        self.reading.peak_hold_db = [floor; 2];
        self.reading.clipped = [false; 2];
        self.reading.clip_count = [0; 2];
    }

    /// Reset all meter, filter, and loudness integration states.
    pub fn reset(&mut self) {
        let floor = self.config.floor.as_f32();
        self.block_peak = [0.0; 2];
        self.block_true_peak = [0.0; 2];
        self.peak_hold_linear = [0.0; 2];
        self.peak_hold_frames_left = [0; 2];
        self.clipped = [false; 2];
        self.clip_count = [0; 2];
        for ch in 0..2 {
            self.rms_ring[ch].fill(0.0);
            self.rms_sum[ch] = 0.0;
            self.tp[ch].reset();
            self.k_shelf[ch].reset();
            self.k_hp[ch].reset();
        }
        self.rms_pos = 0;
        self.rms_filled = 0;
        self.hop_accum = 0.0;
        self.hop_count = 0;
        self.lufs_blocks_3s = [0.0; 30];
        self.lufs_block_pos = 0;
        self.lufs_blocks_seen = 0;
        self.gated_bin_counts.fill(0);
        self.gated_bin_energies.fill(0.0);
        self.gated_total_count = 0;
        self.gated_total_energy = 0.0;
        self.reading = LevelReading {
            peak_linear: [0.0; 2],
            peak_db: [floor; 2],
            peak_hold_db: [floor; 2],
            rms_db: [floor; 2],
            true_peak_db: [floor; 2],
            momentary_lufs: floor,
            short_term_lufs: floor,
            integrated_lufs: floor,
            clipped: [false; 2],
            clip_count: [0; 2],
        };
    }

    #[allow(clippy::cast_precision_loss)]
    fn process_frame(&mut self, l: f32, r: f32) {
        let pair = [l, r];
        let rms_len = self.rms_ring[0].len();
        let mut k_energy_sum = 0.0_f64;

        for (ch, &s) in pair.iter().enumerate() {
            let abs = s.abs();
            if abs > self.block_peak[ch] {
                self.block_peak[ch] = abs;
            }
            // Per-sample peak hold & exponential decay so timing depends strictly on audio time.
            if abs > 0.0 && abs >= self.peak_hold_linear[ch] {
                self.peak_hold_linear[ch] = abs;
                self.peak_hold_frames_left[ch] = self.peak_hold_duration_frames;
            } else if self.peak_hold_frames_left[ch] > 0 {
                self.peak_hold_frames_left[ch] -= 1;
            } else if self.peak_hold_linear[ch] > 0.0 {
                self.peak_hold_linear[ch] =
                    (self.peak_hold_linear[ch] * self.peak_decay_mult_per_frame).max(abs);
            }
            if abs >= self.config.clip_threshold {
                self.clipped[ch] = true;
                self.clip_count[ch] = self.clip_count[ch].saturating_add(1);
            }
            let tp_mag = self.tp[ch].process(s);
            if tp_mag > self.block_true_peak[ch] {
                self.block_true_peak[ch] = tp_mag;
            }

            let sq = f64::from(s) * f64::from(s);
            let old = self.rms_ring[ch][self.rms_pos];
            self.rms_ring[ch][self.rms_pos] = sq;
            self.rms_sum[ch] = (self.rms_sum[ch] - old + sq).max(0.0);

            // ITU-R BS.1770 K-weighting: shelf -> high-pass -> squared energy.
            let y1 = self.k_shelf[ch].process(f64::from(s));
            let y2 = self.k_hp[ch].process(y1);
            k_energy_sum += y2 * y2;
        }

        self.rms_pos = (self.rms_pos + 1) % rms_len;
        self.rms_filled = (self.rms_filled + 1).min(rms_len);

        // Accumulate 100 ms hop for 400 ms momentary and 3.0 s short-term LUFS.
        self.hop_accum += k_energy_sum;
        self.hop_count += 1;
        if self.hop_count >= self.hop_100ms_frames {
            let mean_sq = self.hop_accum / (self.hop_count as f64);
            self.hop_accum = 0.0;
            self.hop_count = 0;

            self.lufs_blocks_3s[self.lufs_block_pos] = mean_sq;
            self.lufs_block_pos = (self.lufs_block_pos + 1) % 30;
            self.lufs_blocks_seen = self.lufs_blocks_seen.saturating_add(1);

            if self.lufs_blocks_seen >= 4 {
                let mut sum_400ms = 0.0_f64;
                for back in 1..=4 {
                    let idx = (self.lufs_block_pos + 30 - back) % 30;
                    sum_400ms += self.lufs_blocks_3s[idx];
                }
                let e_400ms = sum_400ms * 0.25;
                let block_lufs = LUFS_OFFSET + 10.0 * e_400ms.max(1e-20).log10();
                if block_lufs > ABSOLUTE_GATE_LUFS {
                    let bin = lufs_histogram_bin(block_lufs);
                    self.gated_bin_counts[bin] = self.gated_bin_counts[bin].saturating_add(1);
                    self.gated_bin_energies[bin] += e_400ms;
                    self.gated_total_count = self.gated_total_count.saturating_add(1);
                    self.gated_total_energy += e_400ms;
                }
            }
        }
    }
}
