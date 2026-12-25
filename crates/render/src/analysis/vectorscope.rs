//! Stereo vectorscope (goniometer / Lissajous) and phase-correlation / stereo-width analyzer.

use super::{AnalysisError, clean_sample};
use std::f32::consts::FRAC_1_SQRT_2;

/// Configuration for [`VectorscopeAnalyzer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct VectorscopeConfig {
    /// Retained stereo sample pairs for the XY point cloud (`16..=16384`).
    pub max_points: usize,
    /// Sliding window length in frames for correlation, balance, and width (`16..=65536`).
    pub metrics_window_frames: usize,
    /// Rotate axes by 45° so mono (`L == R`) plots vertically (M/S goniometer convention).
    pub rotate_45_deg: bool,
}

impl Default for VectorscopeConfig {
    fn default() -> Self {
        Self {
            max_points: 1024,
            metrics_window_frames: 2048,
            rotate_45_deg: true,
        }
    }
}

impl VectorscopeConfig {
    fn validate(self) -> Result<Self, AnalysisError> {
        if !(16..=16_384).contains(&self.max_points) {
            return Err(AnalysisError::InvalidSize {
                field: "max_points",
            });
        }
        if !(16..=65_536).contains(&self.metrics_window_frames) {
            return Err(AnalysisError::InvalidSize {
                field: "metrics_window_frames",
            });
        }
        Ok(self)
    }
}

/// One normalized XY goniometer point with normalized age (`0.0` = newest, `1.0` = oldest).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct VectorscopePoint {
    pub x: f32,
    pub y: f32,
    pub age: f32,
}

/// Stereo field summary metrics.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[must_use]
pub struct StereoMetrics {
    /// Pearson phase correlation in `[-1.0, +1.0]` (`+1` = mono, `0` = uncorrelated, `-1` = out of phase).
    pub correlation: f32,
    /// Stereo L/R energy balance in `[-1.0, +1.0]` (`-1` = hard left, `0` = centered, `+1` = hard right).
    pub balance: f32,
    /// Stereo width ratio in `[0.0, 1.0]` (`side_rms / (mid_rms + side_rms)`).
    pub width: f32,
}

/// Streaming stereo vectorscope and phase-correlation analyzer.
#[derive(Debug, Clone)]
#[must_use]
pub struct VectorscopeAnalyzer {
    config: VectorscopeConfig,
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    point_pos: usize,
    point_filled: usize,
    // Sliding metrics ring.
    m_l: Vec<f64>,
    m_r: Vec<f64>,
    m_pos: usize,
    m_filled: usize,
    sum_ll: f64,
    sum_rr: f64,
    sum_lr: f64,
    sum_mid: f64,
    sum_side: f64,
    metrics: StereoMetrics,
}

impl VectorscopeAnalyzer {
    /// Prepare a vectorscope analyzer with preallocated rings.
    pub fn new(config: VectorscopeConfig) -> Result<Self, AnalysisError> {
        let config = config.validate()?;
        Ok(Self {
            ring_l: vec![0.0; config.max_points],
            ring_r: vec![0.0; config.max_points],
            point_pos: 0,
            point_filled: 0,
            m_l: vec![0.0; config.metrics_window_frames],
            m_r: vec![0.0; config.metrics_window_frames],
            m_pos: 0,
            m_filled: 0,
            sum_ll: 0.0,
            sum_rr: 0.0,
            sum_lr: 0.0,
            sum_mid: 0.0,
            sum_side: 0.0,
            metrics: StereoMetrics::default(),
            config,
        })
    }

    /// Push interleaved stereo `[L0, R0, L1, R1, ...]` samples.
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        let frames = samples.len() / 2;
        if frames == 0 {
            return;
        }
        let p_len = self.ring_l.len();
        let m_len = self.m_l.len();
        for f in 0..frames {
            let l = clean_sample(samples[f * 2]);
            let r = clean_sample(samples[f * 2 + 1]);

            self.ring_l[self.point_pos] = l;
            self.ring_r[self.point_pos] = r;
            self.point_pos = (self.point_pos + 1) % p_len;
            self.point_filled = (self.point_filled + 1).min(p_len);

            let old_l = self.m_l[self.m_pos];
            let old_r = self.m_r[self.m_pos];
            let old_mid = 0.5 * (old_l + old_r);
            let old_side = 0.5 * (old_l - old_r);

            let nl = f64::from(l);
            let nr = f64::from(r);
            let new_mid = 0.5 * (nl + nr);
            let new_side = 0.5 * (nl - nr);

            self.m_l[self.m_pos] = nl;
            self.m_r[self.m_pos] = nr;
            self.m_pos = (self.m_pos + 1) % m_len;
            self.m_filled = (self.m_filled + 1).min(m_len);

            self.sum_ll = (self.sum_ll - old_l * old_l + nl * nl).max(0.0);
            self.sum_rr = (self.sum_rr - old_r * old_r + nr * nr).max(0.0);
            self.sum_lr = self.sum_lr - old_l * old_r + nl * nr;
            self.sum_mid = (self.sum_mid - old_mid * old_mid + new_mid * new_mid).max(0.0);
            self.sum_side = (self.sum_side - old_side * old_side + new_side * new_side).max(0.0);
        }
        self.recompute_metrics();
    }

    /// Fill `out` with chronological goniometer XY points (`age = 1.0` oldest -> `0.0` newest).
    #[allow(clippy::cast_precision_loss)]
    pub fn points(&self, out: &mut Vec<VectorscopePoint>) {
        out.clear();
        let count = self.point_filled;
        if count == 0 {
            return;
        }
        out.reserve(count);
        let len = self.ring_l.len();
        let oldest = (self.point_pos + len - count) % len;
        let inv_span = if count > 1 {
            1.0 / (count - 1) as f32
        } else {
            0.0
        };

        for i in 0..count {
            let idx = (oldest + i) % len;
            let l = self.ring_l[idx];
            let r = self.ring_r[idx];
            let (x, y) = if self.config.rotate_45_deg {
                // M/S goniometer: X = Side (L - R)/sqrt(2), Y = Mid (L + R)/sqrt(2).
                ((l - r) * FRAC_1_SQRT_2, (l + r) * FRAC_1_SQRT_2)
            } else {
                (l, r)
            };
            let age = 1.0 - (i as f32) * inv_span;
            out.push(VectorscopePoint { x, y, age });
        }
    }

    /// Latest computed stereo correlation, balance, and width metrics.
    pub const fn metrics(&self) -> StereoMetrics {
        self.metrics
    }

    /// Active configuration.
    pub const fn config(&self) -> VectorscopeConfig {
        self.config
    }

    /// Reset all history buffers and metrics.
    pub fn reset(&mut self) {
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        self.point_pos = 0;
        self.point_filled = 0;
        self.m_l.fill(0.0);
        self.m_r.fill(0.0);
        self.m_pos = 0;
        self.m_filled = 0;
        self.sum_ll = 0.0;
        self.sum_rr = 0.0;
        self.sum_lr = 0.0;
        self.sum_mid = 0.0;
        self.sum_side = 0.0;
        self.metrics = StereoMetrics::default();
    }

    fn recompute_metrics(&mut self) {
        let denom = (self.sum_ll * self.sum_rr).sqrt();
        let correlation = if denom > 1e-12 {
            (self.sum_lr / denom).clamp(-1.0, 1.0) as f32
        } else {
            0.0
        };

        let rms_l = self.sum_ll.sqrt();
        let rms_r = self.sum_rr.sqrt();
        let total_lr = rms_l + rms_r;
        let balance = if total_lr > 1e-12 {
            ((rms_r - rms_l) / total_lr).clamp(-1.0, 1.0) as f32
        } else {
            0.0
        };

        let rms_mid = self.sum_mid.sqrt();
        let rms_side = self.sum_side.sqrt();
        let total_ms = rms_mid + rms_side;
        let width = if total_ms > 1e-12 {
            (rms_side / total_ms).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        self.metrics = StereoMetrics {
            correlation,
            balance,
            width,
        };
    }
}
