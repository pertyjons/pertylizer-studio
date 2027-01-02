//! Shared double-precision Cytomic TPT State Variable Filter (SVF) coefficient and
//! frequency-response math for the 6-band parametric equalizer.
//!
//! Both the real-time audio kernel (`perty-engine`) and the Studio EQ curve preview
//! (`pertylizer-studio`) compute their filter sections from this module so the displayed
//! transfer curve matches the rendered audio exactly. Unlike direct-form biquads, the
//! trapezoidal-integrated SVF keeps uniformly scaled integrator states across frequency and
//! Q, remaining stable under rapid real-time parameter modulation at high Q and high sample
//! rates.

use crate::effects::EqShape;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// Number of fixed bands in the parametric equalizer.
pub const EQ_BANDS: usize = 6;

/// Fourth-order Butterworth first-stage Q: `1 / (2 cos(pi/8))`.
const BUTTERWORTH_4_Q1: f64 = 0.541_196_100_146_197;
/// Fourth-order Butterworth second-stage Q: `1 / (2 cos(3*pi/8))`.
const BUTTERWORTH_4_Q2: f64 = 1.306_562_964_876_376_6;
/// Minimum quality factor admitted by the coefficient generator.
const MIN_Q: f64 = 0.05;
/// Maximum normalized cutoff frequency (`f / sample_rate`) to preserve stability near Nyquist.
const MAX_NORMALIZED_FREQ: f64 = 0.495;
/// Minimum finite squared magnitude floor when converting to decibels (`-240 dB`).
const MIN_MAGNITUDE_SQ: f64 = 1e-24;

/// Prepared second-order Cytomic TPT SVF section.
///
/// Per-sample tick:
/// ```text
/// v3 = x - ic2eq
/// v1 = a1 * ic1eq + a2 * v3
/// v2 = ic2eq + a2 * ic1eq + a3 * v3
/// ic1eq = 2 * v1 - ic1eq
/// ic2eq = 2 * v2 - ic2eq
/// y = m0 * x + m1 * v1 + m2 * v2
/// ```
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SvfSection {
    /// Pre-warped tangent cutoff `g` (used by analytical frequency response).
    pub g: f64,
    /// Damping `k = 1 / Q_eff` (used by analytical frequency response).
    pub k: f64,
    /// Integrator matrix coefficient `1 / (1 + g * (g + k))`.
    pub a1: f64,
    /// Integrator matrix coefficient `g * a1`.
    pub a2: f64,
    /// Integrator matrix coefficient `g * a2`.
    pub a3: f64,
    /// Direct input mix coefficient.
    pub m0: f64,
    /// Bandpass tap mix coefficient.
    pub m1: f64,
    /// Lowpass tap mix coefficient.
    pub m2: f64,
}

impl SvfSection {
    /// Unity pass-through section (`y = x`, state untouched).
    pub const IDENTITY: Self = Self {
        g: 0.0,
        k: 0.0,
        a1: 0.0,
        a2: 0.0,
        a3: 0.0,
        m0: 1.0,
        m1: 0.0,
        m2: 0.0,
    };

    fn from_params(g: f64, k: f64, m0: f64, m1: f64, m2: f64) -> Self {
        let den = 1.0 + g * (g + k);
        if !den.is_finite() || den <= 1e-18 {
            return Self::IDENTITY;
        }
        let a1 = 1.0 / den;
        let a2 = g * a1;
        let a3 = g * a2;
        let out = Self {
            g,
            k,
            a1,
            a2,
            a3,
            m0,
            m1,
            m2,
        };
        if out.is_finite() { out } else { Self::IDENTITY }
    }

    /// True if every coefficient is finite.
    #[must_use]
    pub const fn is_finite(self) -> bool {
        self.g.is_finite()
            && self.k.is_finite()
            && self.a1.is_finite()
            && self.a2.is_finite()
            && self.a3.is_finite()
            && self.m0.is_finite()
            && self.m1.is_finite()
            && self.m2.is_finite()
    }

    /// True if this stage is an exact unity pass-through.
    #[must_use]
    pub fn is_identity(self) -> bool {
        self == Self::IDENTITY
    }

    /// Squared magnitude response `|H(e^{j w})|^2` evaluated at `tan_half_w = tan(pi * f / fs)`.
    ///
    /// Exact bilinear-warped analog prototype evaluation:
    /// `H(i u) = m0 + (m1 * i u + m2) / ((1 - u^2) + i k u)`, where `u = tan(w/2) / g`.
    #[must_use]
    pub fn magnitude_squared(self, tan_half_w: f64) -> f64 {
        if self.is_identity() || self.g <= 0.0 {
            return 1.0;
        }
        if !tan_half_w.is_finite() {
            // Limit as u -> infinity is m0^2.
            return (self.m0 * self.m0).max(0.0);
        }
        let u = tan_half_w / self.g;
        let one_minus_u2 = 1.0 - u * u;
        let re_d = one_minus_u2;
        let im_d = self.k * u;
        let den = re_d * re_d + im_d * im_d;
        if den <= MIN_MAGNITUDE_SQ || !den.is_finite() {
            return 1.0;
        }
        let re_n = self.m0 * one_minus_u2 + self.m2;
        let im_n = (self.m0 * self.k + self.m1) * u;
        let num = re_n * re_n + im_n * im_n;
        if !num.is_finite() {
            return 1.0;
        }
        (num / den).max(0.0)
    }
}

/// Parameters describing one EQ band for coefficient and response calculation.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqBandSpec {
    /// Whether this band contributes to the filter chain.
    pub enabled: bool,
    /// Filter topology and slope.
    pub shape: EqShape,
    /// Center or corner frequency in Hz.
    pub frequency_hz: f64,
    /// Boost or cut in dB (used by shelf and bell shapes).
    pub gain_db: f64,
    /// Quality factor / resonance.
    pub q: f64,
}

fn high_pass(g: f64, q: f64) -> SvfSection {
    let k = 1.0 / q.max(MIN_Q);
    SvfSection::from_params(g, k, 1.0, -k, -1.0)
}

fn low_pass(g: f64, q: f64) -> SvfSection {
    let k = 1.0 / q.max(MIN_Q);
    SvfSection::from_params(g, k, 0.0, 0.0, 1.0)
}

fn low_shelf(g: f64, gain_db: f64, q: f64) -> SvfSection {
    let a = 10.0_f64.powf(gain_db / 40.0);
    let g_s = g / a.sqrt();
    let k = 1.0 / q.max(MIN_Q);
    SvfSection::from_params(g_s, k, 1.0, k * (a - 1.0), a * a - 1.0)
}

fn high_shelf(g: f64, gain_db: f64, q: f64) -> SvfSection {
    let a = 10.0_f64.powf(gain_db / 40.0);
    let g_s = g * a.sqrt();
    let k = 1.0 / q.max(MIN_Q);
    SvfSection::from_params(g_s, k, a * a, k * (1.0 - a) * a, 1.0 - a * a)
}

fn bell(g: f64, gain_db: f64, q: f64) -> SvfSection {
    let a = 10.0_f64.powf(gain_db / 40.0);
    let k = 1.0 / (q.max(MIN_Q) * a);
    SvfSection::from_params(g, k, 1.0, k * (a * a - 1.0), 0.0)
}

fn notch(g: f64, q: f64) -> SvfSection {
    let k = 1.0 / q.max(MIN_Q);
    SvfSection::from_params(g, k, 1.0, -k, 0.0)
}

/// Compute the cascaded 1- or 2-stage SVF pair for a single EQ band.
///
/// Unused second stages (and disabled bands) return [`SvfSection::IDENTITY`].
/// Frequencies are clamped strictly inside `(0, 0.495 * sample_rate_hz)` so coefficients
/// remain finite and stable from 20 Hz at 192 kHz up to Nyquist.
pub fn band_sections(spec: EqBandSpec, sample_rate_hz: f64) -> [SvfSection; 2] {
    if !spec.enabled
        || !sample_rate_hz.is_finite()
        || sample_rate_hz <= 0.0
        || !spec.frequency_hz.is_finite()
        || !spec.gain_db.is_finite()
        || !spec.q.is_finite()
    {
        return [SvfSection::IDENTITY; 2];
    }
    let max_hz = (sample_rate_hz * MAX_NORMALIZED_FREQ).max(1.0);
    let hz = spec.frequency_hz.clamp(1.0, max_hz);
    let g = (PI * (hz / sample_rate_hz)).tan();
    let q = spec.q.max(MIN_Q);
    let q_scale = (q / FRAC_1_SQRT_2).max(MIN_Q);
    match spec.shape {
        EqShape::LowCut12 => [high_pass(g, q), SvfSection::IDENTITY],
        EqShape::LowCut24 => [
            high_pass(g, BUTTERWORTH_4_Q1),
            high_pass(g, BUTTERWORTH_4_Q2 * q_scale),
        ],
        EqShape::LowShelf => [low_shelf(g, spec.gain_db, q), SvfSection::IDENTITY],
        EqShape::Bell => [bell(g, spec.gain_db, q), SvfSection::IDENTITY],
        EqShape::Notch => [notch(g, q), SvfSection::IDENTITY],
        EqShape::HighShelf => [high_shelf(g, spec.gain_db, q), SvfSection::IDENTITY],
        EqShape::HighCut12 => [low_pass(g, q), SvfSection::IDENTITY],
        EqShape::HighCut24 => [
            low_pass(g, BUTTERWORTH_4_Q1),
            low_pass(g, BUTTERWORTH_4_Q2 * q_scale),
        ],
    }
}

fn eval_tan_half_w(freq_hz: f64, sample_rate_hz: f64) -> f64 {
    let ratio = (freq_hz / sample_rate_hz).clamp(0.0, 0.499_999);
    (PI * ratio).tan()
}

/// Evaluate the magnitude response in decibels of a single EQ band at `freq_hz`.
#[must_use]
pub fn band_response_db(spec: EqBandSpec, freq_hz: f64, sample_rate_hz: f64) -> f64 {
    response_db(&[spec], 0.0, freq_hz, sample_rate_hz)
}

/// Evaluate the combined magnitude response in decibels of all EQ bands plus `output_trim_db`.
#[must_use]
pub fn response_db(
    bands: &[EqBandSpec],
    output_trim_db: f64,
    freq_hz: f64,
    sample_rate_hz: f64,
) -> f64 {
    if !sample_rate_hz.is_finite() || sample_rate_hz <= 0.0 {
        return output_trim_db;
    }
    let tan_half_w = eval_tan_half_w(freq_hz, sample_rate_hz);
    let mut mag_sq = 1.0_f64;
    for &band in bands {
        if !band.enabled {
            continue;
        }
        let stages = band_sections(band, sample_rate_hz);
        mag_sq *= stages[0].magnitude_squared(tan_half_w);
        if !stages[1].is_identity() {
            mag_sq *= stages[1].magnitude_squared(tan_half_w);
        }
    }
    10.0 * mag_sq.max(MIN_MAGNITUDE_SQ).log10() + output_trim_db
}

#[cfg(test)]
mod tests;
