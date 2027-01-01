//! Pure scalar DSP conversion helpers shared by real-time node kernels and preparation.
//!
//! Kept in a scanned `REGION` module separate from `node/kernels.rs` so that every
//! helper is audited by `tests/render_loop_purity.rs` while `node/kernels.rs` itself
//! remains free of exponential composition calls under `SOUND-INV-023`.

use crate::controller::BipolarValue;
use crate::quantities::{Decibels, Hertz, MidiNote, Milliseconds, SampleRate, Seconds, Semitones};

/// Exponential FM modulation (±2 octaves per unit CV), clamped to `[0.01, 100_000]` Hz.
#[inline]
pub(crate) fn apply_fm(freq: Hertz, cv: BipolarValue) -> Hertz {
    let modulated = apply_fm_hz(freq.as_f32(), cv.as_f32());
    Hertz::new(modulated).unwrap_or(Hertz::ZERO)
}

/// Exponential FM modulation on a raw finite Hz value (±2 octaves per unit CV,
/// CV saturated to `[-1, 1]`), clamped to `[0.01, 100_000]` Hz.
#[inline]
pub(crate) fn apply_fm_hz(base_hz: f32, cv: f32) -> f32 {
    if cv == 0.0 {
        return base_hz.clamp(0.01, 100_000.0);
    }
    let clamped_cv = if cv.is_finite() {
        cv.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    (base_hz * (clamped_cv * 2.0).exp2()).clamp(0.01, 100_000.0)
}

/// 1V/octave pitch CV offset in octaves, bounded to `[-8.0, 8.0]` (16-octave finite span).
///
/// Covers multi-octave 1V/oct sources such as `TuringMachine` (`0..=2` octaves) and
/// `PitchTracker` without risking `exp2()` overflow.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub(crate) struct PitchCvOctaves(f32);

impl PitchCvOctaves {
    #[inline]
    pub(crate) fn saturating(octaves: f32) -> Self {
        if octaves.is_finite() {
            Self(octaves.clamp(-8.0, 8.0))
        } else {
            Self(0.0)
        }
    }

    #[inline]
    pub(crate) const fn as_f32(self) -> f32 {
        self.0
    }
}

/// 1V/octave CV pitch tracking (`freq * 2^cv`).
#[inline]
pub(crate) fn apply_cv(freq: Hertz, cv: PitchCvOctaves) -> Hertz {
    Hertz::new(freq.as_f32() * cv.as_f32().exp2()).unwrap_or(Hertz::ZERO)
}

/// Bilinear-transform tangent coefficient `tan(pi * clamped_freq / rate)`.
#[inline]
pub(crate) fn to_tan_coeff(freq_hz: f32, rate: SampleRate) -> f32 {
    let clamped = freq_hz.max(0.0).min(rate.as_f32() * 0.499);
    (std::f32::consts::PI * clamped / rate.as_f32()).tan()
}

/// One-pole exponential coefficient `exp(-2*pi * freq / rate)`.
#[inline]
pub(crate) fn to_exp_coeff(freq: Hertz, rate: SampleRate) -> f32 {
    (-std::f32::consts::TAU * freq.as_f32() / rate.as_f32()).exp()
}

/// Phase increment per sample (`freq / rate`).
#[inline]
pub(crate) fn phase_increment(freq: Hertz, rate: SampleRate) -> f32 {
    freq.as_f32() / rate.as_f32()
}

/// One-pole smoothing coefficient from seconds (`exp(-1 / (secs * rate))`).
#[inline]
pub(crate) fn secs_to_exp_coeff(secs: Seconds, rate: SampleRate) -> f32 {
    let s = secs.as_f32();
    if s > 0.0 {
        (-1.0 / (s * rate.as_f32())).exp()
    } else {
        0.0
    }
}

/// One-pole smoothing coefficient from milliseconds (`exp(-1 / (secs * rate))`).
#[inline]
pub(crate) fn ms_to_exp_coeff(ms: Milliseconds, rate: SampleRate) -> f32 {
    let secs = ms.as_f32() / 1000.0;
    if secs > 0.0 {
        (-1.0 / (secs * rate.as_f32())).exp()
    } else {
        0.0
    }
}

/// Rounded sample count for a duration in milliseconds at `rate`.
#[inline]
pub(crate) fn ms_to_samples(ms: Milliseconds, rate: SampleRate) -> usize {
    ((ms.as_f32() / 1000.0) * rate.as_f32()).round() as usize
}

/// Linear amplitude multiplier from decibels (`10^(db / 20)`).
#[inline]
pub(crate) fn db_to_linear(db: Decibels) -> f32 {
    10.0_f32.powf(db.as_f32() / 20.0)
}

/// Linear amplitude multiplier from a raw decibel scalar (`10^(db / 20)`).
#[inline]
pub(crate) fn db_to_linear_f32(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Equal-temperament pitch ratio from semitones (`2^(st / 12)`).
#[inline]
pub(crate) fn semitones_to_ratio(st: Semitones) -> f32 {
    (st.as_f32() / 12.0).exp2()
}

/// Equal-temperament pitch ratio from cents (`2^(cents / 1200)`).
#[inline]
pub(crate) fn cents_to_ratio(cents: crate::quantities::PitchCents) -> f32 {
    (cents.as_f32() / 1200.0).exp2()
}

/// Default 12-TET reference pitch (A4 = 440 Hz) used by `ModalResonator` when its
/// execution scope declares no [`crate::tuning::PreparedTuning`].
#[inline]
pub(crate) fn midi_note_to_frequency_12tet(note: MidiNote) -> Hertz {
    let hz = 440.0 * 2.0_f32.powf((f32::from(note.as_u8()) - 69.0) / 12.0);
    Hertz::new(hz).unwrap_or(Hertz::A4)
}

/// Exponential rate multiplier for LFO `rate_cv` (`2^(cv * 2)`, matching ±2 octaves per
/// unit CV in `apply_fm`, with non-finite input neutralized to `1.0`).
#[inline]
pub(crate) fn lfo_rate_cv_scale(cv: f32) -> f64 {
    if cv.is_finite() {
        (f64::from(cv.clamp(-1.0, 1.0)) * 2.0).exp2()
    } else {
        1.0
    }
}

/// Constant-power stereo pan gains `(left, right)` for a bipolar pan in `[-1, 1]`.
#[inline]
pub(crate) fn pan_gains(pan: f32) -> (f32, f32) {
    let clamped = if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let angle = (clamped + 1.0) * std::f32::consts::FRAC_PI_4;
    (angle.cos(), angle.sin())
}

/// The corner of the feedback filter of the bucket-brigade delay, 800 Hz through 12 kHz.
pub(crate) fn bbd_tone(tone: f32) -> f32 {
    800.0 * 15.0_f32.powf(tone)
}

/// The number of steps of a bit depth, which may be a fraction.
pub(crate) fn bit_steps(bits: f32) -> f32 {
    bits.exp2()
}

/// How much faster a sample plays when it is tuned up, precise enough for a long one.
pub(crate) fn tuning_factor(cents: crate::quantities::PitchCents) -> f64 {
    (f64::from(cents.as_f32()) / 1_200.0).exp2()
}
