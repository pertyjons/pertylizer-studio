//! K-weighting filters and true-peak detection.
use super::*;

/// Direct Form II transposed biquad filter in f64 for ITU-R BS.1770 K-weighting.
#[derive(Debug, Clone, Copy)]
pub(super) struct Biquad64 {
    pub(super) b0: f64,
    pub(super) b1: f64,
    pub(super) b2: f64,
    pub(super) a1: f64,
    pub(super) a2: f64,
    pub(super) z1: f64,
    pub(super) z2: f64,
}

impl Biquad64 {
    /// Stage 1: ITU-R BS.1770 high-shelf pre-filter (+4 dB above ~1681.97 Hz) computed via
    /// bilinear transform for any sample rate (exact match to BS.1770 table at 48 kHz).
    pub(super) fn k_weight_shelf(fs: f64) -> Self {
        let db = 3.999_843_853_973_347;
        let f0 = 1_681.974_450_955_533;
        let q = 0.707_175_236_955_419_6;
        let k = (PI * f0 / fs).tan();
        let vh = 10.0_f64.powf(db / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        let b0 = (vh + vb * k / q + k * k) / a0;
        let b1 = 2.0 * (k * k - vh) / a0;
        let b2 = (vh - vb * k / q + k * k) / a0;
        let a1 = 2.0 * (k * k - 1.0) / a0;
        let a2 = (1.0 - k / q + k * k) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Stage 2: ITU-R BS.1770 revised low-frequency B-weighting high-pass (~38.14 Hz).
    ///
    /// Uses the BS.1770-4 reference numerator `[1.0, -2.0, 1.0]` (unity high-frequency gain)
    /// paired with the bilinear-transformed feedback poles so 1 kHz calibration matches the
    /// standard table without a `-0.043 dB` `/a0` attenuation bias.
    pub(super) fn k_weight_highpass(fs: f64) -> Self {
        let f0 = 38.135_470_876_024_44;
        let q = 0.500_327_037_323_877_3;
        let k = (PI * f0 / fs).tan();
        let a0 = 1.0 + k / q + k * k;
        let b0 = 1.0;
        let b1 = -2.0;
        let b2 = 1.0;
        let a1 = 2.0 * (k * k - 1.0) / a0;
        let a2 = (1.0 - k / q + k * k) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    pub(super) fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    pub(super) fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

#[derive(Debug, Clone)]
pub(super) struct TruePeakDetector {
    pub(super) phases: [[f32; TRUE_PEAK_TAPS]; 4],
    pub(super) history: [f32; TRUE_PEAK_TAPS],
    pub(super) pos: usize,
}

impl TruePeakDetector {
    #[allow(clippy::cast_precision_loss)]
    pub(super) fn new() -> Self {
        let mut phases = [[0.0_f32; TRUE_PEAK_TAPS]; 4];
        let total = 4 * TRUE_PEAK_TAPS;
        let center = (total as f64 - 1.0) * 0.5;
        for (p, phase_taps) in phases.iter_mut().enumerate() {
            let mut sum = 0.0_f64;
            for (t, dst) in phase_taps.iter_mut().enumerate() {
                let idx = t * 4 + p;
                let n = idx as f64 - center;
                // sinc(n / 4) with Hann window over 48 taps.
                let sinc = if n.abs() < 1e-12 {
                    1.0
                } else {
                    let arg = PI * n * 0.25;
                    arg.sin() / arg
                };
                let win = 0.5 - 0.5 * (2.0 * PI * idx as f64 / (total as f64 - 1.0)).cos();
                let coeff = sinc * win;
                sum += coeff;
                *dst = coeff as f32;
            }
            if sum.abs() > 1e-12 {
                let inv = (1.0 / sum) as f32;
                for c in phase_taps.iter_mut() {
                    *c *= inv;
                }
            }
        }
        Self {
            phases,
            history: [0.0; TRUE_PEAK_TAPS],
            pos: 0,
        }
    }

    /// Feed one sample and return the maximum interpolated magnitude across all 4 sub-samples.
    #[inline]
    pub(super) fn process(&mut self, sample: f32) -> f32 {
        self.history[self.pos] = sample;
        let mut max_abs = sample.abs();
        for phase in &self.phases {
            let mut acc = 0.0_f32;
            let mut idx = self.pos;
            for &coeff in phase {
                acc += coeff * self.history[idx];
                idx = if idx == 0 {
                    TRUE_PEAK_TAPS - 1
                } else {
                    idx - 1
                };
            }
            let mag = acc.abs();
            if mag > max_abs {
                max_abs = mag;
            }
        }
        self.pos = (self.pos + 1) % TRUE_PEAK_TAPS;
        max_abs
    }

    pub(super) fn reset(&mut self) {
        self.history = [0.0; TRUE_PEAK_TAPS];
        self.pos = 0;
    }
}
