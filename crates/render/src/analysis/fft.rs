//! Pure-Rust radix-2 Cooley-Tukey FFT and calibrated windowing for off-thread analysis.

use super::{DecibelFloor, DisplayGain, linear_to_db};
use perty_core::units::DeviceSampleRate;
use std::f64::consts::TAU;

/// Supported power-of-two FFT sizes for spectral and STFT analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[must_use]
pub enum FftSize {
    N256,
    N512,
    N1024,
    #[default]
    N2048,
    N4096,
    N8192,
}

impl FftSize {
    /// Number of time-domain samples in one FFT frame.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        match self {
            Self::N256 => 256,
            Self::N512 => 512,
            Self::N1024 => 1024,
            Self::N2048 => 2048,
            Self::N4096 => 4096,
            Self::N8192 => 8192,
        }
    }

    /// Number of non-negative frequency bins (`N / 2 + 1`, DC through Nyquist inclusive).
    #[must_use]
    pub const fn bin_count(self) -> usize {
        self.as_usize() / 2 + 1
    }

    /// Center frequency in Hz of bin `index` at `sample_rate`.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn bin_frequency_hz(self, sample_rate: DeviceSampleRate, index: usize) -> f32 {
        (index as f64 * f64::from(sample_rate.as_u32()) / self.as_usize() as f64) as f32
    }
}

/// Window function applied prior to the forward FFT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[must_use]
pub enum WindowFunction {
    /// Classic Hann window (good frequency/sidelobe balance).
    #[default]
    Hann,
    /// 4-term Blackman-Harris window (-92 dB sidelobes).
    BlackmanHarris,
    /// Flat-top window (accurate peak amplitude calibration).
    FlatTop,
    /// Rectangular (unwindowed).
    Rectangular,
}

impl WindowFunction {
    /// Evaluate window weight at sample index `i` of `len`.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn weight(self, i: usize, len: usize) -> f64 {
        if len <= 1 {
            return 1.0;
        }
        let phase = TAU * (i as f64) / (len as f64);
        match self {
            Self::Rectangular => 1.0,
            Self::Hann => 0.5 - 0.5 * phase.cos(),
            Self::BlackmanHarris => {
                0.35875 - 0.48829 * phase.cos() + 0.14128 * (2.0 * phase).cos()
                    - 0.01168 * (3.0 * phase).cos()
            }
            Self::FlatTop => {
                0.215_578_95 - 0.416_631_58 * phase.cos() + 0.277_263_158 * (2.0 * phase).cos()
                    - 0.083_578_947 * (3.0 * phase).cos()
                    + 0.006_947_368 * (4.0 * phase).cos()
            }
        }
    }
}

/// Precomputed radix-2 FFT plan with reusable scratch buffers (zero allocation per call).
#[derive(Debug, Clone)]
#[must_use]
pub struct FftPlan {
    size: FftSize,
    window: WindowFunction,
    bit_rev: Vec<usize>,
    twiddle_re: Vec<f64>,
    twiddle_im: Vec<f64>,
    window_weights: Vec<f64>,
    coherent_gain: f64,
    scratch_re: Vec<f64>,
    scratch_im: Vec<f64>,
}

impl FftPlan {
    /// Precompute tables for `size` and `window`.
    #[allow(clippy::cast_precision_loss)]
    pub fn new(size: FftSize, window: WindowFunction) -> Self {
        let n = size.as_usize();
        let bits = n.trailing_zeros();
        let mut bit_rev = vec![0usize; n];
        for (i, slot) in bit_rev.iter_mut().enumerate() {
            let mut x = i;
            let mut rev = 0usize;
            for _ in 0..bits {
                rev = (rev << 1) | (x & 1);
                x >>= 1;
            }
            *slot = rev;
        }

        let half = n / 2;
        let mut twiddle_re = Vec::with_capacity(half);
        let mut twiddle_im = Vec::with_capacity(half);
        for k in 0..half {
            let angle = -TAU * (k as f64) / (n as f64);
            twiddle_re.push(angle.cos());
            twiddle_im.push(angle.sin());
        }

        let mut window_weights = Vec::with_capacity(n);
        let mut weight_sum = 0.0_f64;
        for i in 0..n {
            let w = window.weight(i, n);
            weight_sum += w;
            window_weights.push(w);
        }
        let coherent_gain = if weight_sum > 0.0 {
            weight_sum / (n as f64)
        } else {
            1.0
        };

        Self {
            size,
            window,
            bit_rev,
            twiddle_re,
            twiddle_im,
            window_weights,
            coherent_gain,
            scratch_re: vec![0.0; n],
            scratch_im: vec![0.0; n],
        }
    }

    /// Configured FFT size.
    pub const fn size(&self) -> FftSize {
        self.size
    }

    /// Configured window function.
    pub const fn window(&self) -> WindowFunction {
        self.window
    }

    /// Compute calibrated single-sided magnitude spectrum in dBFS into `mag_db_out`
    /// (`size.bin_count()` bins, where a `0 dBFS` full-scale sine peak reads `0.0 dBFS`).
    pub fn forward_magnitude_db(
        &mut self,
        input: &[f32],
        floor: DecibelFloor,
        mag_db_out: &mut [f32],
    ) {
        self.forward_magnitude_db_scaled(input, DisplayGain::UNITY, floor, mag_db_out);
    }

    /// Compute calibrated single-sided magnitude spectrum in dBFS with validated linear `gain`
    /// applied before flooring so digital silence remains at `floor` regardless of display gain.
    #[allow(clippy::cast_precision_loss)]
    pub fn forward_magnitude_db_scaled(
        &mut self,
        input: &[f32],
        gain: DisplayGain,
        floor: DecibelFloor,
        mag_db_out: &mut [f32],
    ) {
        let n = self.size.as_usize();
        let bins = self.size.bin_count();
        if input.len() < n || mag_db_out.len() < bins {
            return;
        }
        let linear_gain = f64::from(gain.as_f32());

        // Apply window and bit-reversal permutation in one pass.
        for i in 0..n {
            let sample = input[i];
            let clean = if sample.is_finite() {
                f64::from(sample)
            } else {
                0.0
            };
            let dst = self.bit_rev[i];
            self.scratch_re[dst] = clean * self.window_weights[i];
            self.scratch_im[dst] = 0.0;
        }

        // Iterative Cooley-Tukey decimation-in-time butterflies.
        let mut len = 2usize;
        while len <= n {
            let half = len / 2;
            let step = n / len;
            let mut start = 0usize;
            while start < n {
                for j in 0..half {
                    let tw_idx = j * step;
                    let wr = self.twiddle_re[tw_idx];
                    let wi = self.twiddle_im[tw_idx];

                    let u_idx = start + j;
                    let v_idx = u_idx + half;
                    let ur = self.scratch_re[u_idx];
                    let ui = self.scratch_im[u_idx];
                    let vr = self.scratch_re[v_idx];
                    let vi = self.scratch_im[v_idx];

                    let tr = wr * vr - wi * vi;
                    let ti = wr * vi + wi * vr;

                    self.scratch_re[u_idx] = ur + tr;
                    self.scratch_im[u_idx] = ui + ti;
                    self.scratch_re[v_idx] = ur - tr;
                    self.scratch_im[v_idx] = ui - ti;
                }
                start += len;
            }
            len <<= 1;
        }

        // Calibrate single-sided spectrum: DC and Nyquist scaled by 1/(N*cg),
        // interior bins scaled by 2/(N*cg) so a 1.0-amplitude sine reads 0.0 dBFS.
        let norm_dc = 1.0 / (n as f64 * self.coherent_gain);
        let norm_ac = 2.0 * norm_dc;

        for (bin, out) in mag_db_out.iter_mut().take(bins).enumerate() {
            let re = self.scratch_re[bin];
            let im = self.scratch_im[bin];
            let scale = if bin == 0 || bin == n / 2 {
                norm_dc
            } else {
                norm_ac
            };
            let mag = (re * re + im * im).sqrt() * scale * linear_gain;
            *out = linear_to_db(mag as f32, floor);
        }
    }
}
