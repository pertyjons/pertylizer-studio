//! Native V2 multi-waveform oscillator with PolyBLEP, causal minimum-phase MinBLEP,
//! PolyBLAMP, closed-form O(1) DSF, FM/PM/PWM/cross-mod, hard sync, and intra-voice
//! stereo unison.
//!
//! Audited under `tests/render_loop_purity.rs` (`REGION`): allocation-free,
//! lock-free, I/O-free, and panic-free on the audio thread.

use super::{
    MAX_OSCILLATOR_UNISON, OscillatorAntiAlias, OscillatorFmMode, OscillatorSettings,
    OscillatorUnisonCount, OscillatorWaveform, PitchGlideState, PreparedPitchGlide,
};
use crate::dsp::{Phase, StereoBalance};
use crate::dsp_math;
use crate::hash::RtRng;
use crate::quantities::{Hertz, PitchCents, SampleRate};

/// Reference pitch (A4 = 440 Hz) used to interpret `settings.frequency` as the
/// authored frequency at the reference note.
const REFERENCE_A4_HZ: f32 = 440.0;

/// Maximum unison voices in fixed state arrays.
const MAX_UNISON: usize = MAX_OSCILLATOR_UNISON as usize;

/// MinBLEP sinc lobes per side (8 output samples total).
pub(crate) const MINBLEP_ZERO_CROSSINGS: usize = 4;

/// MinBLEP oversampling factor per zero crossing.
pub(crate) const MINBLEP_OVERSAMPLING: usize = 32;

/// Total MinBLEP lookup entries (`2 * 4 * 32 + 1 = 257`).
pub(crate) const MINBLEP_LEN: usize = 2 * MINBLEP_ZERO_CROSSINGS * MINBLEP_OVERSAMPLING + 1;

/// Length of the causal MinBLEP transition in output samples (`256 / 32 = 8`).
pub(crate) const MINBLEP_SAMPLES: f32 = (2 * MINBLEP_ZERO_CROSSINGS) as f32;

/// MinBLEP sinc cutoff as a fraction of output Nyquist (`0.9 * fs/2`) so the
/// Blackman transition band attenuates before folding across Nyquist.
const MINBLEP_CUTOFF_RATIO: f64 = 0.9;

/// Power-of-two FFT length (`~4x` `MINBLEP_LEN = 257`) for compile-time real-cepstrum
/// minimum-phase conversion, keeping cepstral time-aliasing negligible.
const MINBLEP_FFT_LEN: usize = 1024;

/// Domain-separated RNG salt for oscillator unison phase randomization.
const OSCILLATOR_RNG_SALT: u64 = 0x4F53_4301;

/// Closed-form DSF geometric harmonic rolloff (`0 < a < 1`).
pub(crate) const DSF_ROLLOFF: f32 = 0.85;

/// Compile-time `sin(x)` in `f64` for constructing [`MINBLEP_TABLE`].
const fn const_sin_f64(mut x: f64) -> f64 {
    const PI: f64 = std::f64::consts::PI;
    const TAU: f64 = std::f64::consts::TAU;
    const FRAC_PI_2: f64 = std::f64::consts::FRAC_PI_2;

    let k = (x / TAU) as i64;
    x -= (k as f64) * TAU;
    while x > PI {
        x -= TAU;
    }
    while x < -PI {
        x += TAU;
    }
    if x > FRAC_PI_2 {
        x = PI - x;
    } else if x < -FRAC_PI_2 {
        x = -PI - x;
    }

    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    let mut n = 1_u32;
    while n <= 14 {
        let denom = ((2 * n) * (2 * n + 1)) as f64;
        term = -term * x2 / denom;
        sum += term;
        n += 1;
    }
    sum
}

/// Compile-time `cos(x)` in `f64` for constructing [`MINBLEP_TABLE`].
const fn const_cos_f64(x: f64) -> f64 {
    const_sin_f64(x + std::f64::consts::FRAC_PI_2)
}

/// Compile-time `sqrt(x)` in `f64` via Newton-Raphson.
const fn const_sqrt_f64(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut g = if x > 1.0 { x * 0.5 } else { 1.0 };
    let mut i = 0;
    while i < 40 {
        g = 0.5 * (g + x / g);
        i += 1;
    }
    g
}

/// Compile-time `ln(x)` in `f64` for positive `x` via range reduction to `[0.75, 1.5)`
/// and `atanh` series `ln(m) = 2 * sum_{k>=0} y^(2k+1)/(2k+1)` where `y = (m-1)/(m+1)`.
const fn const_ln_f64(mut x: f64) -> f64 {
    const LN_2: f64 = std::f64::consts::LN_2;
    if x <= 0.0 {
        return -1e30;
    }
    let mut exp = 0_i32;
    while x >= 1.5 {
        x *= 0.5;
        exp += 1;
    }
    while x < 0.75 {
        x *= 2.0;
        exp -= 1;
    }
    let y = (x - 1.0) / (x + 1.0);
    let y2 = y * y;
    let mut term = y;
    let mut sum = y;
    let mut k = 1_u32;
    while k <= 20 {
        term *= y2;
        sum += term / (2 * k + 1) as f64;
        k += 1;
    }
    2.0 * sum + (exp as f64) * LN_2
}

/// Compile-time `exp(x)` in `f64` via range reduction `x = k*ln(2) + r`.
const fn const_exp_f64(x: f64) -> f64 {
    const LN_2: f64 = std::f64::consts::LN_2;
    let k = if x >= 0.0 {
        (x / LN_2 + 0.5) as i32
    } else {
        (x / LN_2 - 0.5) as i32
    };
    let r = x - (k as f64) * LN_2;
    let mut term = 1.0_f64;
    let mut sum = 1.0_f64;
    let mut n = 1_u32;
    while n <= 22 {
        term = term * r / (n as f64);
        sum += term;
        n += 1;
    }
    let mut scale = 1.0_f64;
    if k > 0 {
        let mut i = 0;
        while i < k {
            scale *= 2.0;
            i += 1;
        }
    } else if k < 0 {
        let mut i = 0;
        while i < -k {
            scale *= 0.5;
            i += 1;
        }
    }
    sum * scale
}

/// In-place radix-2 Cooley-Tukey FFT (`MINBLEP_FFT_LEN = 1024`) at compile time.
const fn const_fft(
    mut re: [f64; MINBLEP_FFT_LEN],
    mut im: [f64; MINBLEP_FFT_LEN],
    inverse: bool,
) -> ([f64; MINBLEP_FFT_LEN], [f64; MINBLEP_FFT_LEN]) {
    const N: usize = MINBLEP_FFT_LEN;
    // Bit-reversal permutation.
    let mut j = 0_usize;
    let mut i = 1_usize;
    while i < N {
        let mut bit = N >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
        i += 1;
    }

    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2_usize;
    while len <= N {
        let half = len >> 1;
        let angle = sign * std::f64::consts::TAU / (len as f64);
        let wlen_re = const_cos_f64(angle);
        let wlen_im = const_sin_f64(angle);
        let mut start = 0_usize;
        while start < N {
            let mut w_re = 1.0_f64;
            let mut w_im = 0.0_f64;
            let mut k = 0_usize;
            while k < half {
                let u_re = re[start + k];
                let u_im = im[start + k];
                let v_re = re[start + k + half] * w_re - im[start + k + half] * w_im;
                let v_im = re[start + k + half] * w_im + im[start + k + half] * w_re;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + half] = u_re - v_re;
                im[start + k + half] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                let next_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
                w_im = next_im;
                k += 1;
            }
            start += len;
        }
        len <<= 1;
    }

    if inverse {
        let inv_n = 1.0 / (N as f64);
        let mut idx = 0;
        while idx < N {
            re[idx] *= inv_n;
            im[idx] *= inv_n;
            idx += 1;
        }
    }
    (re, im)
}

/// Build a genuine causal minimum-phase band-limited step (MinBLEP) table at compile
/// time via Brandt's (2001) real-cepstrum method:
/// 1. Blackman-windowed sinc (`4` zero crossings, `32x` oversampled).
/// 2. Log-magnitude spectrum -> inverse FFT -> real cepstrum.
/// 3. Minimum-phase liftering (`c[0]`, `2*c[1..N/2]`, `c[N/2]`, zeros above `N/2`).
/// 4. Forward FFT -> complex exponential -> inverse FFT -> minimum-phase impulse.
/// 5. Cumulative integration normalized to `[0, 1]` with `table[last] == 1.0`.
const fn build_minblep_table() -> [f32; MINBLEP_LEN] {
    const N: usize = MINBLEP_FFT_LEN;
    const PI: f64 = std::f64::consts::PI;
    const TAU: f64 = std::f64::consts::TAU;
    let m_last = MINBLEP_LEN - 1;

    // 1. Blackman-windowed sinc (`0.9 * Nyquist` cutoff), zero-padded to N.
    let mut re = [0.0_f64; N];
    let im = [0.0_f64; N];
    let mut i = 0;
    while i <= m_last {
        let x = ((i as f64 / MINBLEP_OVERSAMPLING as f64) - MINBLEP_ZERO_CROSSINGS as f64)
            * MINBLEP_CUTOFF_RATIO;
        let sinc = if x > -1e-10 && x < 1e-10 {
            1.0
        } else {
            let px = x * PI;
            const_sin_f64(px) / px
        };
        let t = i as f64 / m_last as f64;
        let window = 0.42 - 0.5 * const_cos_f64(TAU * t) + 0.08 * const_cos_f64(2.0 * TAU * t);
        re[i] = sinc * window;
        i += 1;
    }

    // 2. Forward FFT -> log magnitude spectrum -> IFFT = real cepstrum.
    let (spec_re, spec_im) = const_fft(re, im, false);
    let mut log_re = [0.0_f64; N];
    let mut k = 0;
    while k < N {
        let mag = const_sqrt_f64(spec_re[k] * spec_re[k] + spec_im[k] * spec_im[k]);
        let floored = if mag > 1e-12 { mag } else { 1e-12 };
        log_re[k] = const_ln_f64(floored);
        k += 1;
    }
    let (mut cep_re, _) = const_fft(log_re, im, true);

    // 3. Minimum-phase cepstral window.
    let half = N >> 1;
    let mut c = 1;
    while c < half {
        cep_re[c] *= 2.0;
        c += 1;
    }
    let mut c2 = half + 1;
    while c2 < N {
        cep_re[c2] = 0.0;
        c2 += 1;
    }

    // 4. FFT -> complex exp -> IFFT = causal minimum-phase impulse.
    let (mp_log_re, mp_log_im) = const_fft(cep_re, im, false);
    let mut mp_spec_re = [0.0_f64; N];
    let mut mp_spec_im = [0.0_f64; N];
    let mut m = 0;
    while m < N {
        let gain = const_exp_f64(mp_log_re[m]);
        mp_spec_re[m] = gain * const_cos_f64(mp_log_im[m]);
        mp_spec_im[m] = gain * const_sin_f64(mp_log_im[m]);
        m += 1;
    }
    let (mp_impulse, _) = const_fft(mp_spec_re, mp_spec_im, true);

    // 5. Integrate minimum-phase impulse and normalize so the settled step equals 1.0.
    let mut integrated = [0.0_f64; MINBLEP_LEN];
    let mut sum = 0.0_f64;
    let mut idx = 0;
    while idx <= m_last {
        sum += mp_impulse[idx];
        integrated[idx] = sum;
        idx += 1;
    }
    let last = integrated[m_last];
    let mut out = [0.0_f32; MINBLEP_LEN];
    let mut j = 0;
    while j <= m_last {
        out[j] = if last > 1e-10 || last < -1e-10 {
            (integrated[j] / last) as f32
        } else {
            0.0
        };
        j += 1;
    }
    out[m_last] = 1.0;
    out
}

/// Compile-time integral `∫_0^MINBLEP_SAMPLES (1 - B(t)) dt` in output samples.
///
/// Delaying a `-2.0` sawtooth reset step by the causal MinBLEP group delay introduces
/// a DC shift of `+2.0 * MINBLEP_DC_OFFSET * dt`; subtracting it restores zero DC
/// across all frequencies (square/pulse rising and falling edges cancel automatically).
const fn compute_minblep_dc_offset(table: &[f32; MINBLEP_LEN]) -> f32 {
    let m_last = MINBLEP_LEN - 1;
    let mut sum = 0.5 * (1.0 - table[0] as f64) + 0.5 * (1.0 - table[m_last] as f64);
    let mut i = 1;
    while i < m_last {
        sum += 1.0 - table[i] as f64;
        i += 1;
    }
    (sum / MINBLEP_OVERSAMPLING as f64) as f32
}

/// Compile-time causal minimum-phase BLEP step table (zero heap or runtime init).
pub(crate) const MINBLEP_TABLE: [f32; MINBLEP_LEN] = build_minblep_table();

/// Exact causal group-delay DC area of [`MINBLEP_TABLE`] in output samples.
const MINBLEP_DC_OFFSET: f32 = compute_minblep_dc_offset(&MINBLEP_TABLE);

/// Polynomial Band-Limited Step (PolyBLEP) residual near phase wrap `0 / 1`.
#[inline]
#[must_use]
pub(crate) fn poly_blep(t: f32, dt: f32) -> f32 {
    let dt = dt.max(f32::EPSILON);
    if t < dt {
        let x = t / dt;
        2.0 * x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + 2.0 * x + 1.0
    } else {
        0.0
    }
}

/// Non-negative Polynomial Band-Limited rAMP (PolyBLAMP) kernel for a `+1` slope
/// change at `dist == 0`: `dt * (1 - |dist| / dt)^3 / 6` for `|dist| < dt`.
#[inline]
#[must_use]
pub(crate) fn poly_blamp(dist: f32, dt: f32) -> f32 {
    let dt = dt.max(f32::EPSILON);
    let abs_d = dist.abs();
    if abs_d < dt {
        let x = 1.0 - abs_d / dt;
        dt * x * x * x / 6.0
    } else {
        0.0
    }
}

/// Linear interpolation lookup in [`MINBLEP_TABLE`] for `fractional_pos` in `[0, 1]`.
#[inline]
#[must_use]
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn minblep_lookup(fractional_pos: f32) -> f32 {
    let clamped = fractional_pos.clamp(0.0, 1.0);
    let pos = clamped * (MINBLEP_LEN - 1) as f32;
    let idx = pos as usize;
    let frac = pos - idx as f32;
    match (MINBLEP_TABLE.get(idx), MINBLEP_TABLE.get(idx + 1)) {
        (Some(&a), Some(&b)) => a * (1.0 - frac) + b * frac,
        _ => MINBLEP_TABLE[MINBLEP_LEN - 1],
    }
}

/// Causal minimum-phase BLEP residual `(B(d) - 1.0)` summed over all active recent
/// edges since `phase` wrapped past `0`.
///
/// Multiply by the step size `delta_y` and add to the naive waveform:
/// - Sawtooth (`delta_y = -2.0` at `p = 0`): `saw - 2.0 * minblep_residual(p, dt)`
/// - Rising edge (`delta_y = +2.0`): `wave + 2.0 * minblep_residual(p, dt)`
/// - Falling edge (`delta_y = -2.0`): `wave - 2.0 * minblep_residual(p_since_edge, dt)`
///
/// At high frequencies (`1 / dt < MINBLEP_SAMPLES`), up to 4 cycles (the current edge
/// plus 3 prior cycles) can overlap inside the 8-sample window
/// (`dt <= 0.499 => 1 / dt >= 2.004`); all overlapping tails are summed without branch
/// starvation.
#[inline]
#[must_use]
pub(crate) fn minblep_residual(phase_since_edge: f32, dt: f32) -> f32 {
    let dt = dt.max(f32::EPSILON);
    let mut d = phase_since_edge / dt;
    if d >= MINBLEP_SAMPLES {
        return 0.0;
    }
    let period_samples = 1.0 / dt;
    let mut sum = minblep_lookup(d / MINBLEP_SAMPLES) - 1.0;
    d += period_samples;
    for _ in 1..4 {
        if d >= MINBLEP_SAMPLES {
            break;
        }
        sum += minblep_lookup(d / MINBLEP_SAMPLES) - 1.0;
        d += period_samples;
    }
    sum
}

/// Closed-form O(1) Discrete Summation Formula (Moorer 1976) for a strictly
/// band-limited, zero-DC `num_harmonics`-harmonic waveform:
///
/// `s_N(theta) = sum_{k=1..=N} a^(k-1) * sin(k * theta)`
/// `           = (sin(theta) - a^N * sin((N+1)*theta) + a^(N+1) * sin(N*theta))`
/// `             / (1 - 2*a*cos(theta) + a^2)`
///
/// Normalized to stay bounded near `[-1, 1]` across all `num_harmonics >= 1`.
#[inline]
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub(crate) fn dsf_sawtooth(phase: Phase, num_harmonics: u32, rolloff: f32) -> f32 {
    if num_harmonics == 0 {
        return 0.0;
    }
    let a = rolloff.clamp(0.001, 0.999);
    let theta = phase.as_f32() * std::f32::consts::TAU;
    let n = num_harmonics.min(i32::MAX as u32) as i32;
    let nf = n as f32;
    let a_n = a.powi(n);
    let a_n1 = a_n * a;

    let sin_t = theta.sin();
    let cos_t = theta.cos();
    let denom = 1.0 - 2.0 * a * cos_t + a * a;
    let numer = sin_t - a_n * ((nf + 1.0) * theta).sin() + a_n1 * (nf * theta).sin();
    let raw = numer / denom;

    // Peak of `s_inf` is `1 / (1 - a^2)` and peak of `s_1` is `1.0`.
    // Scaling by `(1 - a^2) / (1 - a^(N+1))` gives exact unit peak at both `N = 1`
    // and `N -> inf` (with mild Gibbs-like reinforcement up to ~1.25 near `N = 5`).
    let scale = (1.0 - a * a) / (1.0 - a_n1);
    raw * scale
}

/// Prepared immutable parameters and precomputed unison tables for `Oscillator`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreparedOscillator {
    /// Authored controls.
    pub settings: OscillatorSettings,
    /// Render sample rate.
    pub rate: SampleRate,
    /// Precomputed pitch multiplier `(frequency / 440) * 2^(octave/12) * 2^(detune/1200)`.
    pub(crate) pitch_scale: f32,
    /// Prepared pitch glide coefficient (per-oscillator `glide_time` or scope glide).
    pub(crate) glide: PreparedPitchGlide,
    /// Per-unison-voice frequency detune multipliers.
    pub(crate) unison_detune_ratios: [f32; MAX_UNISON],
    /// Per-unison-voice constant-power stereo pan gains `(left, right)`.
    pub(crate) unison_pan_gains: [(f32, f32); MAX_UNISON],
    /// Unison normalization gain (`1 / sqrt(n)`).
    pub(crate) unison_norm_gain: f32,
}

/// The frequency of each unison voice relative to the note, spread evenly over `cents`.
fn unison_ratios(voices: OscillatorUnisonCount, cents: f32) -> [f32; MAX_UNISON] {
    let mut ratios = [1.0_f32; MAX_UNISON];
    let n = voices.as_usize();
    if n > 1 {
        for (j, ratio) in ratios.iter_mut().take(n).enumerate() {
            let t = (j as f32) / (n - 1) as f32 * 2.0 - 1.0;
            *ratio = dsp_math::cents_to_ratio(
                PitchCents::new(t * cents * 0.5).unwrap_or(PitchCents::ZERO),
            );
        }
    }
    ratios
}

impl PreparedOscillator {
    /// The unison voices' frequencies relative to the note, spread over `cents`.
    #[must_use]
    pub(crate) fn detuned_ratios(&self, cents: f32) -> [f32; MAX_UNISON] {
        unison_ratios(self.settings.unison_voices, cents)
    }

    /// Prepare oscillator tables from validated authored settings and sample rate.
    ///
    /// Returns `Err("pitch scaling")` if derived pitch scaling leaves the finite
    /// positive domain, or `Err("unison_detune")` if a multi-voice unison detune
    /// ratio leaves the finite positive domain.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn new(
        settings: OscillatorSettings,
        rate: SampleRate,
        glide: PreparedPitchGlide,
    ) -> Result<Self, &'static str> {
        let ref_ratio = settings.frequency.as_f32() / REFERENCE_A4_HZ;
        let octave_mult = dsp_math::semitones_to_ratio(settings.octave);
        let detune_mult = dsp_math::cents_to_ratio(settings.detune);
        let pitch_scale = ref_ratio * octave_mult * detune_mult;
        if !pitch_scale.is_finite() || pitch_scale <= 0.0 {
            return Err("pitch scaling");
        }

        let n = settings.unison_voices.as_usize();
        let unison_detune_ratios =
            unison_ratios(settings.unison_voices, settings.unison_detune.as_f32());
        if (unison_detune_ratios.iter()).any(|ratio| !ratio.is_finite() || *ratio <= 0.0) {
            return Err("unison_detune");
        }
        let center = StereoBalance::CENTER.gains();
        let mut unison_pan_gains = [(center.0.as_f32(), center.1.as_f32()); MAX_UNISON];

        if n > 1 {
            let spread = settings.unison_spread.as_f32();
            let denom = (n - 1) as f32;
            for j in 0..n {
                let t = (j as f32) / denom * 2.0 - 1.0;
                let (l, r) = StereoBalance::saturating(t * spread).gains();
                unison_pan_gains[j] = (l.as_f32(), r.as_f32());
            }
        }

        let unison_norm_gain = if n <= 1 { 1.0 } else { 1.0 / (n as f32).sqrt() };
        Ok(Self {
            settings,
            rate,
            pitch_scale,
            glide,
            unison_detune_ratios,
            unison_pan_gains,
            unison_norm_gain,
        })
    }

    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    fn sample_at_dt(
        &self,
        freq_hz: f32,
        dt: f32,
        phase: Phase,
        phase_mod: f32,
        effective_pw: f32,
    ) -> f32 {
        let phase_offset = self.settings.phase.as_f32();
        let p_phase =
            if phase_mod == 0.0 && phase_offset == 0.0 && (0.0..1.0).contains(&phase.as_f32()) {
                phase
            } else {
                phase.advance(phase_mod).advance(phase_offset)
            };
        let p = p_phase.as_f32();

        match self.settings.waveform {
            OscillatorWaveform::Sine => (p * std::f32::consts::TAU).sin(),
            OscillatorWaveform::Triangle => {
                // `Phase::triangle()` is `4p - 1` on `[0, 0.5)` and `3 - 4p` on `[0.5, 1)`:
                // its slope breaks are at trough `p = 0` (`delta_m = +8`) and peak `p = 0.5`
                // (`delta_m = -8`). Apply PolyBLAMP at those exact corners unless `Raw`.
                let mut tri = p_phase.triangle();
                if self.settings.anti_alias != OscillatorAntiAlias::Raw {
                    let dist_trough = if p > 0.5 { p - 1.0 } else { p };
                    let dist_peak = p - 0.5;
                    tri += poly_blamp(dist_trough, dt) * 8.0;
                    tri -= poly_blamp(dist_peak, dt) * 8.0;
                }
                tri
            }
            OscillatorWaveform::Sawtooth => {
                let mut saw = p_phase.sawtooth();
                match self.settings.anti_alias {
                    OscillatorAntiAlias::PolyBlep => saw -= poly_blep(p, dt),
                    OscillatorAntiAlias::MinBlep => {
                        saw -= 2.0 * minblep_residual(p, dt) + 2.0 * MINBLEP_DC_OFFSET * dt;
                    }
                    OscillatorAntiAlias::Raw => {}
                }
                saw
            }
            OscillatorWaveform::Square => {
                let mut sq = if p < 0.5 { 1.0 } else { -1.0 };
                let p_half = p_phase.advance(0.5).as_f32();
                match self.settings.anti_alias {
                    OscillatorAntiAlias::PolyBlep => {
                        sq += poly_blep(p, dt);
                        sq -= poly_blep(p_half, dt);
                    }
                    OscillatorAntiAlias::MinBlep => {
                        sq += 2.0 * minblep_residual(p, dt);
                        sq -= 2.0 * minblep_residual(p_half, dt);
                    }
                    OscillatorAntiAlias::Raw => {}
                }
                sq
            }
            OscillatorWaveform::Pulse => {
                let mut pulse = if p < effective_pw { 1.0 } else { -1.0 };
                let p_fall = p_phase.advance(1.0 - effective_pw).as_f32();
                match self.settings.anti_alias {
                    OscillatorAntiAlias::PolyBlep => {
                        pulse += poly_blep(p, dt);
                        pulse -= poly_blep(p_fall, dt);
                    }
                    OscillatorAntiAlias::MinBlep => {
                        pulse += 2.0 * minblep_residual(p, dt);
                        pulse -= 2.0 * minblep_residual(p_fall, dt);
                    }
                    OscillatorAntiAlias::Raw => {}
                }
                pulse
            }
            OscillatorWaveform::DsfSaw => {
                let denom = (2.0 * freq_hz).max(f32::EPSILON);
                let num_harmonics =
                    (self.rate.as_f32() / denom).floor().clamp(1.0, 100_000.0) as u32;
                dsf_sawtooth(p_phase, num_harmonics, DSF_ROLLOFF)
            }
        }
    }

    #[inline]
    fn generate_single_sample(
        &self,
        freq_hz: f32,
        phase: Phase,
        phase_mod: f32,
        effective_pw: f32,
    ) -> (f32, Phase) {
        let rate_hz = self.rate.as_f32();
        // Clamp phase increment below Nyquist so BLEP/BLAMP transition windows stay valid.
        let dt = (freq_hz / rate_hz).clamp(0.0, 0.499);
        let sample = self.sample_at_dt(freq_hz, dt, phase, phase_mod, effective_pw);
        (sample, phase.advance(dt))
    }
}

/// Per-voice mutable state for `Oscillator`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OscillatorState {
    /// Current note/slot pitch in Hz before `pitch_scale` (`A4` before first note).
    pub(crate) pitch: Hertz,
    /// Per-voice pitch glide state.
    pub(crate) glide: PitchGlideState,
    /// Per-unison-voice phase accumulators.
    phases: [Phase; MAX_UNISON],
    /// Deterministic RNG for `unison_phase_random`.
    rng: RtRng,
    /// Previous hard-sync input sample for falling-edge detection.
    prev_sync: f32,
}

/// Per-frame modulation and sync inputs for [`OscillatorState::frame`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct OscillatorFrameInputs<'a> {
    /// Combined control + audio FM input sample.
    pub(crate) fm: f32,
    /// Combined control + audio phase-modulation input sample.
    pub(crate) pm: f32,
    /// Combined control + audio PWM input sample.
    pub(crate) pwm: f32,
    /// Whether either PWM input port is patched.
    pub(crate) pwm_connected: bool,
    /// Combined control + audio cross-modulation input sample.
    pub(crate) cross_mod: f32,
    /// Audio-rate hard-sync input sample.
    pub(crate) sync: f32,
    /// Whether the hard-sync input port is patched.
    pub(crate) sync_connected: bool,
    /// Resolved quantum-rate linear output gain, or `None` to use `prepared.settings.level`.
    pub(crate) level: Option<f32>,
    /// The unison detune now, or `None` to use the authored one.
    pub(crate) unison_ratios: Option<&'a [f32; MAX_UNISON]>,
    /// Optional per-note pitch articulation (explicit glide override and post-glide vibrato).
    pub(crate) pitch_articulation: Option<crate::articulation::VoicePitchSample>,
}

/// Output slices populated by [`OscillatorState::render_static_block`].
pub(crate) struct OscillatorBlockOutputs<'a> {
    pub(crate) mono: &'a mut [f32],
    pub(crate) left: Option<&'a mut [f32]>,
    pub(crate) right: Option<&'a mut [f32]>,
    pub(crate) phase: Option<&'a mut [f32]>,
}

impl OscillatorState {
    /// Initial deterministic state for a prepared oscillator instance.
    #[must_use]
    pub(crate) fn initial(settings: OscillatorSettings) -> Self {
        Self {
            pitch: Hertz::A4,
            glide: PitchGlideState::default(),
            phases: [Phase::ZERO; MAX_UNISON],
            rng: RtRng::new(u64::from(settings.seed.as_u32()) ^ OSCILLATOR_RNG_SALT),
            prev_sync: 0.0,
        }
    }

    /// Reset/randomize active unison voice phases on note trigger.
    #[inline]
    pub(crate) fn trigger(&mut self, settings: OscillatorSettings) {
        let n = settings.unison_voices.as_usize();
        let random = settings.unison_phase_random.as_f32();
        for phase in &mut self.phases[..n] {
            *phase = if random > 0.0 {
                Phase::new(self.rng.next_unit() * random)
            } else {
                Phase::ZERO
            };
        }
    }

    /// Render one sample frame, returning `[mono, left, right, raw_phase]`.
    ///
    /// - Instantaneous frequency is clamped to `[0.01, 100_000]` Hz in exponential FM
    ///   mode (`apply_fm_hz` saturates CV to `[-1, 1]`) and `[1.0, 100_000]` Hz in
    ///   linear FM mode; non-finite summed FM/PM/PWM inputs fall back to `0.0` so `NaN`
    ///   cannot latch into `Phase`.
    /// - Per-voice phase increments are clamped to `[0.0, 0.499]` turns per sample.
    /// - Connected PWM modulates `pulse_width` with depth `0.49`, clamped to `[0.01, 0.99]`.
    /// - Hard sync resets voice phases to `frac * voice_dt` on a master falling edge
    ///   (`prev_sync - sync > 0.5`); Stage 2 applies standard wrap-boundary BLEP at the
    ///   reset (matching V1 without a per-voice partial-step sync ring buffer).
    /// - `raw_phase` emits unison voice `0`'s phase accumulator (`-unison_detune / 2`
    ///   when `unison_voices > 1`).
    #[inline]
    #[must_use]
    pub(crate) fn frame(
        &mut self,
        prepared: &PreparedOscillator,
        inputs: OscillatorFrameInputs<'_>,
    ) -> [f32; 4] {
        let unison_ratios = (inputs.unison_ratios).unwrap_or(&prepared.unison_detune_ratios);
        let settings = &prepared.settings;
        let glided_pitch = self.glide.next_sample_articulated(
            self.pitch,
            prepared.glide,
            inputs.pitch_articulation,
        );
        let base_hz = (glided_pitch.as_f32() * prepared.pitch_scale).clamp(0.01, 100_000.0);

        let raw_fm = inputs.fm * settings.fm_amount.as_f32()
            + inputs.cross_mod * settings.cross_mod_amount.as_f32();
        let total_fm = if raw_fm.is_finite() { raw_fm } else { 0.0 };
        let pm = if inputs.pm.is_finite() {
            inputs.pm
        } else {
            0.0
        };
        let pwm = if inputs.pwm.is_finite() {
            inputs.pwm
        } else {
            0.0
        };

        let freq_hz = match settings.fm_mode {
            OscillatorFmMode::Exponential => dsp_math::apply_fm_hz(base_hz, total_fm),
            OscillatorFmMode::Linear => {
                let linear_hz = base_hz + total_fm * base_hz * 4.0;
                if linear_hz.is_finite() {
                    linear_hz.clamp(1.0, 100_000.0)
                } else if linear_hz > 0.0 {
                    100_000.0
                } else {
                    1.0
                }
            }
        };

        let effective_pw = if inputs.pwm_connected {
            (settings.pulse_width.as_f32() + pwm * 0.49).clamp(0.01, 0.99)
        } else {
            settings.pulse_width.as_f32().clamp(0.01, 0.99)
        };

        let n = settings.unison_voices.as_usize();
        if inputs.sync_connected {
            if self.prev_sync - inputs.sync > 0.5 {
                let dt_master = inputs.sync - self.prev_sync + 1.0;
                let t = if dt_master > 1e-6 {
                    ((1.0 - self.prev_sync) / dt_master).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let frac = 1.0 - t;
                let rate_hz = prepared.rate.as_f32();
                for j in 0..n {
                    let voice_dt = ((freq_hz * unison_ratios[j]) / rate_hz).clamp(0.0, 0.499);
                    self.phases[j] = Phase::new(frac * voice_dt);
                }
            }
            self.prev_sync = inputs.sync;
        }

        // Unison voice 0 phase (`-unison_detune / 2` when `unison_voices > 1`).
        let raw_phase = self.phases[0].as_f32();
        let raw_level = inputs.level.unwrap_or(prepared.settings.level.as_f32());
        let level = if raw_level.is_finite() {
            raw_level
        } else {
            0.0
        };

        if n == 1 {
            let (sample, next_phase) =
                prepared.generate_single_sample(freq_hz, self.phases[0], pm, effective_pw);
            self.phases[0] = next_phase;
            let out = sample * level;
            [out, out, out, raw_phase]
        } else {
            let mut left = 0.0_f32;
            let mut right = 0.0_f32;
            let gain = prepared.unison_norm_gain;
            for j in 0..n {
                let voice_freq = freq_hz * unison_ratios[j];
                let (sample, next_phase) =
                    prepared.generate_single_sample(voice_freq, self.phases[j], pm, effective_pw);
                self.phases[j] = next_phase;
                let (pan_l, pan_r) = prepared.unison_pan_gains[j];
                left += sample * pan_l * gain;
                right += sample * pan_r * gain;
            }
            let out_l = left * level;
            let out_r = right * level;
            let mono = (out_l + out_r) * 0.5;
            [mono, out_l, out_r, raw_phase]
        }
    }

    /// Bit-exact block render when no controls, glide movement, or modulation inputs apply.
    pub(crate) fn render_static_block(
        &mut self,
        prepared: &PreparedOscillator,
        unison_ratios: &[f32; MAX_UNISON],
        levels: &[f32],
        mut outputs: OscillatorBlockOutputs<'_>,
    ) {
        let out = &mut *outputs.mono;
        let aux_l = &mut outputs.left;
        let aux_r = &mut outputs.right;
        let aux_phase = &mut outputs.phase;
        let settings = &prepared.settings;
        let authored_level = settings.level.as_f32();
        let glided_pitch = self.glide.current_hz(self.pitch, prepared.glide);
        let base_hz = (glided_pitch.as_f32() * prepared.pitch_scale).clamp(0.01, 100_000.0);
        let freq_hz = match settings.fm_mode {
            OscillatorFmMode::Exponential => base_hz,
            OscillatorFmMode::Linear => base_hz.clamp(1.0, 100_000.0),
        };
        let effective_pw = settings.pulse_width.as_f32().clamp(0.01, 0.99);
        let rate_hz = prepared.rate.as_f32();
        let n = settings.unison_voices.as_usize();

        if n == 1 {
            let dt = (freq_hz / rate_hz).clamp(0.0, 0.499);
            let mut phase = self.phases[0];
            for (i, mono_slot) in out.iter_mut().enumerate() {
                let raw_phase = phase.as_f32();
                let raw_level = levels
                    .get(i)
                    .or(levels.last())
                    .copied()
                    .unwrap_or(authored_level);
                let level = if raw_level.is_finite() {
                    raw_level
                } else {
                    0.0
                };
                let sample = prepared.sample_at_dt(freq_hz, dt, phase, 0.0, effective_pw);
                phase = phase.advance(dt);
                let val = sample * level;
                *mono_slot = val;
                if let Some(buf) = aux_l.as_deref_mut()
                    && let Some(slot) = buf.get_mut(i)
                {
                    *slot = val;
                }
                if let Some(buf) = aux_r.as_deref_mut()
                    && let Some(slot) = buf.get_mut(i)
                {
                    *slot = val;
                }
                if let Some(buf) = aux_phase.as_deref_mut()
                    && let Some(slot) = buf.get_mut(i)
                {
                    *slot = raw_phase;
                }
            }
            self.phases[0] = phase;
        } else {
            let mut voice_freqs = [0.0_f32; MAX_UNISON];
            let mut voice_dts = [0.0_f32; MAX_UNISON];
            for j in 0..n {
                let vf = freq_hz * unison_ratios[j];
                voice_freqs[j] = vf;
                voice_dts[j] = (vf / rate_hz).clamp(0.0, 0.499);
            }
            let gain = prepared.unison_norm_gain;
            for (i, mono_slot) in out.iter_mut().enumerate() {
                let raw_phase = self.phases[0].as_f32();
                let raw_level = levels
                    .get(i)
                    .or(levels.last())
                    .copied()
                    .unwrap_or(authored_level);
                let level = if raw_level.is_finite() {
                    raw_level
                } else {
                    0.0
                };
                let mut left = 0.0_f32;
                let mut right = 0.0_f32;
                for j in 0..n {
                    let phase = self.phases[j];
                    let dt = voice_dts[j];
                    let sample =
                        prepared.sample_at_dt(voice_freqs[j], dt, phase, 0.0, effective_pw);
                    self.phases[j] = phase.advance(dt);
                    let (pan_l, pan_r) = prepared.unison_pan_gains[j];
                    left += sample * pan_l * gain;
                    right += sample * pan_r * gain;
                }
                let out_l = left * level;
                let out_r = right * level;
                *mono_slot = (out_l + out_r) * 0.5;
                if let Some(buf) = aux_l.as_deref_mut()
                    && let Some(slot) = buf.get_mut(i)
                {
                    *slot = out_l;
                }
                if let Some(buf) = aux_r.as_deref_mut()
                    && let Some(slot) = buf.get_mut(i)
                {
                    *slot = out_r;
                }
                if let Some(buf) = aux_phase.as_deref_mut()
                    && let Some(slot) = buf.get_mut(i)
                {
                    *slot = raw_phase;
                }
            }
        }
    }
}
