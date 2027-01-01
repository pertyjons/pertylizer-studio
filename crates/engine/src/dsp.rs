//! Engine-internal real-time DSP primitives and state types.
//!
//! Scanned by `tests/render_loop_purity.rs` (`REGION` / `REGION_MODULES`): every
//! function here must remain allocation-free, lock-free, I/O-free, and panic-free.

use crate::controller::BipolarValue;
use crate::dsp_math;
use crate::quantities::{Gain, SampleRate, Seconds};
use crate::voice::EasingCurve;

/// Buffer index for delay lines and circular buffers.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct BufferIndex(usize);

impl BufferIndex {
    pub(crate) const ZERO: Self = Self(0);

    #[inline]
    pub(crate) const fn as_usize(self) -> usize {
        self.0
    }

    #[inline]
    pub(crate) fn advance(self, buffer_size: usize) -> Self {
        if buffer_size == 0 {
            return self;
        }
        Self((self.0 + 1) % buffer_size)
    }

    #[inline]
    pub(crate) fn delay_read(self, delay_samples: usize, buffer_size: usize) -> Self {
        if buffer_size == 0 {
            return self;
        }
        Self((self.0 + buffer_size - delay_samples.min(buffer_size)) % buffer_size)
    }

    #[inline]
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn read_interpolated(self, buffer: &[f32], delay_samples: f32) -> f32 {
        if buffer.is_empty() {
            return 0.0;
        }
        let len = buffer.len();
        let read_pos = (self.0 as f32 - delay_samples).rem_euclid(len as f32);
        let idx0 = (read_pos as usize) % len;
        let idx1 = (idx0 + 1) % len;
        let frac = read_pos - read_pos.floor();
        let s0 = buffer.get(idx0).copied().unwrap_or(0.0);
        let s1 = buffer.get(idx1).copied().unwrap_or(0.0);
        s0 * (1.0 - frac) + s1 * frac
    }

    #[inline]
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn read_interpolated_newest(self, buffer: &[f32], delay_from_newest: f32) -> f32 {
        if buffer.is_empty() {
            return 0.0;
        }
        let len = buffer.len();
        let read_pos = (self.0 as f32 - 1.0 - delay_from_newest).rem_euclid(len as f32);
        let idx0 = (read_pos as usize) % len;
        let idx1 = (idx0 + 1) % len;
        let frac = read_pos - read_pos.floor();
        let s0 = buffer.get(idx0).copied().unwrap_or(0.0);
        let s1 = buffer.get(idx1).copied().unwrap_or(0.0);
        s0 * (1.0 - frac) + s1 * frac
    }
}

/// Noise generator state (xorshift32).
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoiseState(u32);

impl NoiseState {
    pub(crate) const DEFAULT: Self = Self(0x1234_5678);

    #[inline]
    pub(crate) const fn new(seed: u32) -> Self {
        Self(if seed == 0 { 0x1234_5678 } else { seed })
    }

    #[inline]
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn next_bipolar(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        let sample = self.0 as usize;
        let max = u32::MAX as usize;
        (sample as f32 / max as f32) * 2.0 - 1.0
    }
}

impl Default for NoiseState {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Filter state variable for one-pole IIR filters.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct FilterState(f32);

impl FilterState {
    pub(crate) const ZERO: Self = Self(0.0);

    #[inline]
    pub(crate) const fn new(value: f32) -> Self {
        Self(value)
    }

    #[inline]
    pub(crate) const fn as_f32(self) -> f32 {
        self.0
    }

    #[inline]
    pub(crate) fn one_pole(&mut self, input: f32, coeff: f32) -> f32 {
        self.0 = input + (self.0 - input) * coeff;
        self.0
    }

    #[inline]
    pub(crate) fn one_pole_hp(&mut self, input: f32, coeff: f32) -> f32 {
        input - self.one_pole(input, coeff)
    }
}

/// First-order allpass filter state (`y[n] = coeff * x[n] + x[n-1] - coeff * y[n-1]`).
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AllpassState {
    prev_input: f32,
    prev_output: f32,
}

impl AllpassState {
    pub(crate) const ZERO: Self = Self {
        prev_input: 0.0,
        prev_output: 0.0,
    };

    #[inline]
    pub(crate) fn process(&mut self, input: f32, coeff: f32) -> f32 {
        let output = coeff * input + self.prev_input - coeff * self.prev_output;
        self.prev_input = input;
        self.prev_output = output;
        output
    }
}

/// Phase accumulator in `[0, 1)`.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Phase(f32);

impl Phase {
    pub(crate) const ZERO: Self = Self(0.0);

    #[inline]
    pub(crate) fn new(value: f32) -> Self {
        if (0.0..1.0).contains(&value) {
            Self(value)
        } else if (1.0..2.0).contains(&value) {
            // Exact in IEEE-754 by Sterbenz's lemma; matches `rem_euclid(1.0)` bit-for-bit.
            Self(value - 1.0)
        } else {
            Self(value.rem_euclid(1.0))
        }
    }

    #[inline]
    pub(crate) const fn as_f32(self) -> f32 {
        self.0
    }

    #[inline]
    pub(crate) fn advance(self, increment: f32) -> Self {
        if increment == 0.0
            && (0.0..1.0).contains(&self.0)
            && self.0.to_bits() != (-0.0_f32).to_bits()
        {
            return self;
        }
        Self::new(self.0 + increment)
    }

    #[inline]
    pub(crate) fn advance_fract(self, increment: f32) -> Self {
        Self((self.0 + increment).fract())
    }

    #[inline]
    pub(crate) fn triangle(self) -> f32 {
        if self.0 < 0.5 {
            4.0 * self.0 - 1.0
        } else {
            3.0 - 4.0 * self.0
        }
    }

    #[inline]
    pub(crate) fn sawtooth(self) -> f32 {
        2.0 * self.0 - 1.0
    }
}

/// Stereo panning position in `[-1, 1]` with constant-power gain calculation.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StereoBalance(BipolarValue);

impl Default for StereoBalance {
    fn default() -> Self {
        Self::CENTER
    }
}

impl StereoBalance {
    pub(crate) const CENTER: Self = Self(BipolarValue::CENTER);

    #[inline]
    pub(crate) fn saturating(value: f32) -> Self {
        Self(BipolarValue::saturating(value))
    }

    #[inline]
    pub(crate) fn gains(self) -> (Gain, Gain) {
        let angle = (self.0.as_f32() + 1.0) * 0.25 * std::f32::consts::PI;
        let left = Gain::new(angle.cos()).unwrap_or(Gain::SILENT);
        let right = Gain::new(angle.sin()).unwrap_or(Gain::SILENT);
        (left, right)
    }
}

/// Single stereo audio sample.
#[must_use]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct StereoSample {
    pub(crate) left: f32,
    pub(crate) right: f32,
}

impl StereoSample {
    #[inline]
    pub(crate) const fn from_mono(mono: f32) -> Self {
        Self {
            left: mono,
            right: mono,
        }
    }

    #[inline]
    pub(crate) fn apply_pan(self, pan: StereoBalance) -> Self {
        let (left_gain, right_gain) = pan.gains();
        Self {
            left: self.left * left_gain.as_f32(),
            right: self.right * right_gain.as_f32(),
        }
    }
}

/// One-pole exponential parameter smoother.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OnePoleSmooth {
    state: FilterState,
    coeff: f32,
}

impl OnePoleSmooth {
    #[inline]
    pub(crate) fn new(time: Seconds, sample_rate: SampleRate) -> Self {
        Self {
            state: FilterState::ZERO,
            coeff: dsp_math::secs_to_exp_coeff(time, sample_rate),
        }
    }

    #[inline]
    #[must_use]
    pub(crate) fn process(&mut self, target: f32) -> f32 {
        self.state.one_pole(target, self.coeff)
    }

    #[inline]
    pub(crate) fn set(&mut self, value: f32) {
        self.state = FilterState::new(value);
    }

    #[inline]
    pub(crate) fn set_time(&mut self, time: Seconds, sample_rate: SampleRate) {
        self.coeff = dsp_math::secs_to_exp_coeff(time, sample_rate);
    }
}

impl Default for OnePoleSmooth {
    fn default() -> Self {
        Self {
            state: FilterState::ZERO,
            coeff: 0.0,
        }
    }
}

/// Compute Penner easing position for `t` in `[0, 1]`.
#[must_use]
pub(crate) fn easing_position(curve: EasingCurve, t: f32, overshoot: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match curve {
        EasingCurve::Linear => t,
        EasingCurve::QuadOut => {
            let u = 1.0 - t;
            1.0 - u * u
        }
        EasingCurve::CubicOut => {
            let u = 1.0 - t;
            1.0 - u * u * u
        }
        EasingCurve::QuartOut => {
            let u = 1.0 - t;
            1.0 - u * u * u * u
        }
        EasingCurve::QuintOut => {
            let u = 1.0 - t;
            1.0 - u * u * u * u * u
        }
        EasingCurve::ExpoOut => {
            if t >= 1.0 {
                1.0
            } else {
                1.0 - 2.0_f32.powf(-10.0 * t)
            }
        }
        EasingCurve::CircOut => {
            let u = t - 1.0;
            (1.0 - u * u).sqrt()
        }
        EasingCurve::BackOut => {
            let c1 = overshoot * 3.0;
            let c3 = c1 + 1.0;
            let u = t - 1.0;
            1.0 + c3 * u * u * u + c1 * u * u
        }
        EasingCurve::ElasticOut => {
            if t <= 0.0 {
                0.0
            } else if t >= 1.0 {
                1.0
            } else {
                let amplitude = 1.0 + overshoot * 0.5;
                let period = 0.3;
                let s = period / 4.0;
                amplitude
                    * 2.0_f32.powf(-10.0 * t)
                    * ((t - s) * std::f32::consts::TAU / period).sin()
                    + 1.0
            }
        }
        EasingCurve::BounceOut => bounce_out(t),
    }
}

fn bounce_out(t: f32) -> f32 {
    let n1: f32 = 7.5625;
    let d1: f32 = 2.75;
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984_375
    }
}

/// Compute normalized Penner easing velocity (first derivative, clamped to `[-1, 1]`).
#[must_use]
pub(crate) fn easing_velocity(curve: EasingCurve, t: f32, overshoot: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let raw = match curve {
        EasingCurve::Linear => 1.0,
        EasingCurve::QuadOut => 2.0 * (1.0 - t),
        EasingCurve::CubicOut => {
            let u = 1.0 - t;
            3.0 * u * u
        }
        EasingCurve::QuartOut => {
            let u = 1.0 - t;
            4.0 * u * u * u
        }
        EasingCurve::QuintOut => {
            let u = 1.0 - t;
            5.0 * u * u * u * u
        }
        EasingCurve::ExpoOut => 10.0 * std::f32::consts::LN_2 * 2.0_f32.powf(-10.0 * t),
        EasingCurve::CircOut => {
            if t <= 0.0 {
                // Right-hand limit as t -> 0+ is +infinity; normalized and clamped to 1.0 below.
                return 1.0;
            }
            let u = t - 1.0;
            let denom = (1.0 - u * u).sqrt();
            if denom > 1e-6 { -u / denom } else { 10.0 }
        }
        EasingCurve::BackOut => {
            let c1 = overshoot * 3.0;
            let c3 = c1 + 1.0;
            let u = t - 1.0;
            3.0 * c3 * u * u + 2.0 * c1 * u
        }
        EasingCurve::ElasticOut => {
            if t <= 0.0 || t >= 1.0 {
                0.0
            } else {
                let amplitude = 1.0 + overshoot * 0.5;
                let period = 0.3;
                let s = period / 4.0;
                let omega = std::f32::consts::TAU / period;
                let exp_part = 2.0_f32.powf(-10.0 * t);
                let sin_arg = (t - s) * omega;
                amplitude
                    * exp_part
                    * (-10.0 * std::f32::consts::LN_2 * sin_arg.sin() + omega * sin_arg.cos())
            }
        }
        EasingCurve::BounceOut => {
            let n1: f32 = 7.5625;
            let d1: f32 = 2.75;
            let local = if t < 1.0 / d1 {
                t
            } else if t < 2.0 / d1 {
                t - 1.5 / d1
            } else if t < 2.5 / d1 {
                t - 2.25 / d1
            } else {
                t - 2.625 / d1
            };
            2.0 * n1 * local
        }
    };
    let max_vel = match curve {
        EasingCurve::Linear => 1.0,
        EasingCurve::QuadOut => 2.0,
        EasingCurve::CubicOut => 3.0,
        EasingCurve::QuartOut => 4.0,
        EasingCurve::QuintOut => 5.0,
        EasingCurve::ExpoOut => 10.0 * std::f32::consts::LN_2,
        EasingCurve::CircOut => 10.0,
        EasingCurve::BackOut => {
            let c1 = overshoot * 3.0;
            let c3 = c1 + 1.0;
            (3.0 * c3 - 2.0 * c1).max(3.0 * c3)
        }
        EasingCurve::ElasticOut => {
            let amplitude = 1.0 + overshoot * 0.5;
            let omega = std::f32::consts::TAU / 0.3;
            let ln2 = std::f32::consts::LN_2;
            amplitude * (100.0 * ln2 * ln2 + omega * omega).sqrt()
        }
        EasingCurve::BounceOut => 2.0 * 7.5625 / 2.75,
    };
    if max_vel > 0.0 && raw.is_finite() {
        (raw / max_vel).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Compute normalized Penner easing acceleration (second derivative, clamped to `[-1, 1]`).
#[must_use]
pub(crate) fn easing_acceleration(curve: EasingCurve, t: f32, overshoot: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let ln2 = std::f32::consts::LN_2;
    let raw = match curve {
        EasingCurve::Linear => 0.0,
        EasingCurve::QuadOut => -2.0,
        EasingCurve::CubicOut => -6.0 * (1.0 - t),
        EasingCurve::QuartOut => {
            let u = 1.0 - t;
            -12.0 * u * u
        }
        EasingCurve::QuintOut => {
            let u = 1.0 - t;
            -20.0 * u * u * u
        }
        EasingCurve::ExpoOut => -100.0 * ln2 * ln2 * 2.0_f32.powf(-10.0 * t),
        EasingCurve::CircOut => {
            let u = t - 1.0;
            let denom = 1.0 - u * u;
            if denom > 1e-6 {
                -1.0 / (denom * denom.sqrt())
            } else {
                0.0
            }
        }
        EasingCurve::BackOut => {
            let c1 = overshoot * 3.0;
            let c3 = c1 + 1.0;
            6.0 * c3 * (t - 1.0) + 2.0 * c1
        }
        EasingCurve::ElasticOut => {
            if t <= 0.0 || t >= 1.0 {
                0.0
            } else {
                let amplitude = 1.0 + overshoot * 0.5;
                let period = 0.3;
                let s = period / 4.0;
                let omega = std::f32::consts::TAU / period;
                let exp_part = 2.0_f32.powf(-10.0 * t);
                let sin_arg = (t - s) * omega;
                amplitude
                    * exp_part
                    * ((100.0 * ln2 * ln2 - omega * omega) * sin_arg.sin()
                        - 20.0 * ln2 * omega * sin_arg.cos())
            }
        }
        EasingCurve::BounceOut => {
            if t < 1.0 {
                2.0 * 7.5625
            } else {
                0.0
            }
        }
    };
    let max_acc = match curve {
        EasingCurve::Linear => 1.0,
        EasingCurve::QuadOut => 2.0,
        EasingCurve::CubicOut => 6.0,
        EasingCurve::QuartOut => 12.0,
        EasingCurve::QuintOut => 20.0,
        EasingCurve::ExpoOut => 100.0 * ln2 * ln2,
        EasingCurve::CircOut => 100.0,
        EasingCurve::BackOut => {
            let c1 = overshoot * 3.0;
            let c3 = c1 + 1.0;
            (6.0 * c3 - 2.0 * c1).abs().max((2.0 * c1).abs()).max(1.0)
        }
        EasingCurve::ElasticOut => {
            let amplitude = 1.0 + overshoot * 0.5;
            let omega = std::f32::consts::TAU / 0.3;
            amplitude * (100.0 * ln2 * ln2 + omega * omega)
        }
        EasingCurve::BounceOut => 2.0 * 7.5625,
    };
    if max_acc > 0.0 && raw.is_finite() {
        (raw / max_acc).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// A value that goes to each new target in a straight line over one quantum, without a click.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Glide(Option<f32>);

impl Glide {
    /// The way to `target` over `frames` frames. The first target is there at once.
    pub(crate) fn to(&mut self, target: f32, frames: usize) -> GlideLine {
        let value = self.0.unwrap_or(target);
        self.0 = Some(target);
        GlideLine {
            value,
            step: (target - value) / frames.max(1) as f32,
            target,
            left: frames,
        }
    }
}

/// The values of a [`Glide`] over one quantum.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GlideLine {
    value: f32,
    step: f32,
    target: f32,
    left: usize,
}

impl GlideLine {
    /// The value at the next frame.
    pub(crate) fn next(&mut self) -> f32 {
        self.left = self.left.saturating_sub(1);
        self.value = if self.left == 0 {
            self.target
        } else {
            self.value + self.step
        };
        self.value
    }

    /// A taken voice has its new value from its first frame.
    pub(crate) const fn settle(&mut self) {
        self.left = 0;
    }
}

/// Interpolate relative to the written frame so the fractional weight stays
/// identical when the ring cursor wraps or an input is shifted in time.
pub(crate) fn relative_tap(line: &[f32], cursor: usize, delay: f32) -> f32 {
    let len = line.len();
    if len == 0 {
        return 0.0;
    }
    let whole = (delay as usize) % len;
    let newer = (cursor % len + len - whole) % len;
    let older = (newer + len - 1) % len;
    line[newer] + (line[older] - line[newer]) * delay.fract()
}
