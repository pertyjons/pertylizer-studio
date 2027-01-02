//! Band-limited mip-mapped wavetable oscillator supporting built-in banks,
//! custom wavetable PCM assets, and phase/amplitude warp modes.

use super::{PitchGlideState, WavetableSelect};
use crate::quantities::{Gain, Hertz, NormalizedValue, Octaves, PitchCents, Seconds};
use crate::sample::SampleRef;
pub use perty_core::oscillator::WavetableWarp;

/// Built-in wavetable bank or custom single-cycle/multi-frame PCM asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavetableSource {
    /// Built-in 5-wave morphing bank.
    Bank(WavetableSelect),
    /// Custom PCM wavetable with explicit cycle geometry (`frame_size` power of 2 in `64..=2048`,
    /// `waves` in `1..=256`).
    Sample {
        /// Plan sample reference.
        sample: SampleRef,
        /// Samples per single cycle (power of 2, `64..=2048`).
        frame_size: u16,
        /// Number of single-cycle frames (`1..=256`).
        waves: u16,
    },
}

/// Authored controls for the band-limited wavetable oscillator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavetableSettings {
    pub source: WavetableSource,
    pub position: NormalizedValue,
    pub warp_mode: WavetableWarp,
    pub warp_amount: NormalizedValue,
    pub detune: PitchCents,
    pub octave: Octaves,
    pub level: Gain,
    pub glide_time: Seconds,
}

impl WavetableSettings {
    /// The frequency relative to the note.
    pub(crate) fn transpose(&self) -> f32 {
        (self.octave.as_i32() as f32 + self.detune.as_f32() / 1200.0).exp2()
    }

    /// Frame size and wave count of the active source.
    #[must_use]
    pub(crate) const fn geometry(&self) -> (usize, usize) {
        match self.source {
            WavetableSource::Bank(_) => (WAVES, LENGTH),
            WavetableSource::Sample {
                frame_size, waves, ..
            } => (waves as usize, frame_size as usize),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavetableState {
    pub(crate) pitch: Hertz,
    pub(crate) phase: crate::dsp::Phase,
    pub(crate) phase_sub: f32,
    pub(crate) glide: PitchGlideState,
}
impl Default for WavetableState {
    fn default() -> Self {
        Self {
            pitch: Hertz::A4,
            phase: crate::dsp::Phase::ZERO,
            phase_sub: 0.0,
            glide: Default::default(),
        }
    }
}

pub(crate) const LENGTH: usize = 512;
pub(crate) const WAVES: usize = 5;
/// Number of octave band-limited mip levels stored per wave (`mip 0` = full bandwidth,
/// `mip MIPS-1` = fundamental sine only, covering up to `MAX_FRAME_SIZE = 2048` where `1024 >> 10 == 1`).
pub(crate) const MIPS: usize = 11;
pub(crate) const MIN_FRAME_SIZE: u16 = 64;
pub(crate) const MAX_FRAME_SIZE: u16 = 2048;
pub(crate) const MAX_WAVES: u16 = 256;

/// Total `f32` samples required for a mip-mapped wavetable with `waves` frames of `frame_size`.
#[must_use]
pub(crate) const fn table_samples(waves: usize, frame_size: usize) -> usize {
    MIPS * waves * frame_size
}

#[path = "wavetable_bank.rs"]
mod bank;
pub(crate) use bank::{prepare_bank, prepare_sample};

/// Lookup one sample from a single mip level with linear interpolation in phase and wave position.
#[inline]
fn lookup_mip(
    mip_slice: &[f32],
    waves: usize,
    frame_size: usize,
    phase: f32,
    pos_scaled: f32,
) -> f32 {
    let wave = (pos_scaled as usize).min(waves - 1);
    let next_wave = (wave + 1).min(waves - 1);
    let at = phase * frame_size as f32;
    let index = (at as usize) % frame_size;
    let next_index = (index + 1) % frame_size;
    let frac = at.fract();

    let base_a = wave * frame_size;
    let a0 = mip_slice.get(base_a + index).copied().unwrap_or(0.0);
    let a1 = mip_slice.get(base_a + next_index).copied().unwrap_or(0.0);
    let val_a = a0 + (a1 - a0) * frac;

    if wave == next_wave {
        return val_a;
    }
    let base_b = next_wave * frame_size;
    let b0 = mip_slice.get(base_b + index).copied().unwrap_or(0.0);
    let b1 = mip_slice.get(base_b + next_index).copied().unwrap_or(0.0);
    let val_b = b0 + (b1 - b0) * frac;
    val_a + (val_b - val_a) * pos_scaled.fract()
}

/// Read a band-limited, mip-interpolated sample with optional phase/amplitude warping.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read(
    tables: &[f32],
    waves: usize,
    frame_size: usize,
    phase: f32,
    position: f32,
    dt: f32,
    warp_mode: WavetableWarp,
    warp_amount: f32,
) -> f32 {
    let mip_stride = waves.saturating_mul(frame_size);
    if waves == 0 || frame_size == 0 || tables.len() != MIPS.saturating_mul(mip_stride) {
        return 0.0;
    }
    let p = phase.clamp(0.0, 0.999_999);
    let w = warp_amount.clamp(0.0, 1.0);
    let (warped_phase, dt_eff, warp_window) = if w <= 0.0 {
        (p, dt, 1.0_f32)
    } else {
        match warp_mode {
            WavetableWarp::None => (p, dt, 1.0),
            WavetableWarp::Fold => (p, dt, 1.0),
            WavetableWarp::Sync => {
                let mult = 1.0 + w * 7.0;
                // Symmetric cosine de-click at both edges of the master cycle, blended smoothly
                // by `w` so there is no jump as warp_amount leaves 0 and no step on non-zero starts.
                let edge = if p < 0.04 {
                    0.5 * (1.0 - (std::f32::consts::PI * p * 25.0).cos())
                } else if p > 0.96 {
                    0.5 * (1.0 + (std::f32::consts::PI * (p - 0.96) * 25.0).cos())
                } else {
                    1.0
                };
                let win = 1.0 - w + w * edge;
                ((p * mult).fract(), dt * mult, win)
            }
            WavetableWarp::Bend => {
                // Smooth algebraic rational phase bend: identity at k = 0, stretches first half as w -> 1.
                let k = w * 3.0;
                let bent = p / (1.0 + k * (1.0 - p));
                let max_slope = 1.0 + k;
                (bent.clamp(0.0, 0.999_999), dt * max_slope, 1.0)
            }
            WavetableWarp::Pwm => {
                let width = 1.0 - 0.85 * w;
                if p < width {
                    let wp = (p / width).clamp(0.0, 0.999_999);
                    // Smooth cosine transition at both edges of the active pulse window so
                    // non-zero-start tables have no step discontinuity into the silent tail.
                    let edge = if wp < 0.04 {
                        0.5 * (1.0 - (std::f32::consts::PI * wp * 25.0).cos())
                    } else if wp > 0.96 {
                        0.5 * (1.0 + (std::f32::consts::PI * (wp - 0.96) * 25.0).cos())
                    } else {
                        1.0
                    };
                    let win = 1.0 - w + w * edge;
                    (wp, dt / width, win)
                } else {
                    return 0.0;
                }
            }
        }
    };

    // Suppress warped carriers whose fundamental reaches Nyquist (`dt_eff >= 0.5`).
    let nyquist_fade = ((0.50 - dt_eff) * 20.0).clamp(0.0, 1.0);
    if nyquist_fade <= 0.0 {
        return 0.0;
    }

    // Choose mip level so the highest harmonic in both crossfaded tables stays below Nyquist:
    // harmonics_limit = (frame_size / 2) / 2^mip <= 0.5 / dt_eff  ==>  mip >= log2(dt_eff * frame_size).
    // Shifting by +1 places `mip_lo` at ceil(log2(dt_eff * frame_size)) and smoothly crossfades
    // to `mip_lo + 1` across the upper quarter of each octave before the top harmonic reaches Nyquist.
    let mip_pos = ((dt_eff.max(0.0) * frame_size as f32).max(0.5).log2() + 1.0)
        .max(0.0)
        .min((MIPS - 1) as f32);
    let mip_lo = (mip_pos as usize).min(MIPS - 1);
    let mip_hi = (mip_lo + 1).min(MIPS - 1);
    let mip_frac = ((mip_pos - mip_lo as f32 - 0.75) * 4.0).clamp(0.0, 1.0);

    let pos_scaled = position.clamp(0.0, 1.0) * (waves - 1) as f32;
    let slice_lo = &tables[mip_lo * mip_stride..(mip_lo + 1) * mip_stride];
    let mut sample = lookup_mip(slice_lo, waves, frame_size, warped_phase, pos_scaled);
    if mip_hi != mip_lo && mip_frac > 0.0 {
        let slice_hi = &tables[mip_hi * mip_stride..(mip_hi + 1) * mip_stride];
        let hi_val = lookup_mip(slice_hi, waves, frame_size, warped_phase, pos_scaled);
        sample += (hi_val - sample) * mip_frac;
    }
    sample *= warp_window * nyquist_fade;

    if warp_mode == WavetableWarp::Fold && w > 0.0 {
        // Keep `sin(eff_a * x)` Bessel sidebands below Nyquist at high pitches (`J_k(a) < -50 dB`
        // for `k > 2.2 * a + 1`) while preserving full 4x fold drive across low and mid pitches.
        let desired_a = (1.0 + w * 3.0) * std::f32::consts::FRAC_PI_2;
        let max_a = ((0.5 / dt.max(1e-5) - 1.0) * 0.45).max(0.0);
        let eff_a = desired_a.min(max_a);
        if eff_a > 0.0 {
            let folded = (sample * eff_a).sin();
            sample = sample * (1.0 - w) + folded * w;
        }
    }
    sample
}
