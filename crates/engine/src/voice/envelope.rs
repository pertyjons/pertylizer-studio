//! Envelope curve shaping and time scaling under ADR-0105 (amending ADR-0042).
//!
//! Audited under `tests/render_loop_purity.rs` (`REGION`): allocation-free,
//! lock-free, I/O-free, and panic-free on the audio thread.

use crate::controller::BipolarValue;
use crate::diagnostics::EnvelopeTimeScaleError;
use crate::quantities::{NormalizedValue, Seconds, SegmentFrames};

/// Strictly positive finite envelope duration multiplier (`> 0.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct EnvelopeTimeScale(f32);

impl EnvelopeTimeScale {
    /// Unity time scaling (`1.0`, unscaled durations).
    pub const UNITY: Self = Self(1.0);

    /// Validate a positive finite envelope time multiplier.
    pub fn new(value: f32) -> Result<Self, EnvelopeTimeScaleError> {
        if value.is_finite() && value > 0.0 {
            Ok(Self(value))
        } else {
            Err(EnvelopeTimeScaleError(value))
        }
    }

    /// Raw multiplier as `f32`.
    #[inline]
    #[must_use]
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl Default for EnvelopeTimeScale {
    fn default() -> Self {
        Self::UNITY
    }
}

/// Authored curve shaping and time-scale controls for [`crate::ir::IrNodeKind::Envelope`].
///
/// Under ADR-0105, `LINEAR` (`time_scale = 1.0`, all curves `0.0`) executes the exact
/// ADR-0042 linear ramp bit-for-bit with zero transcendental calls.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct EnvelopeShaping {
    /// Multiplier applied to resolved attack, decay, and release durations (`> 0.0`).
    pub time_scale: EnvelopeTimeScale,
    /// Attack segment curvature in `[-1, 1]` (`0.0` = linear, `> 0` = convex progress, `< 0` = concave progress).
    pub attack_curve: BipolarValue,
    /// Decay segment curvature in `[-1, 1]`.
    pub decay_curve: BipolarValue,
    /// Release segment curvature in `[-1, 1]`.
    pub release_curve: BipolarValue,
}

/// The settings of an envelope, as its kernel reads them.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct EnvelopeSettings {
    pub attack: Seconds,
    pub decay: Seconds,
    /// The level a held gate settles at.
    pub sustain: NormalizedValue,
    pub release: Seconds,
    /// How much the velocity scales the level.
    pub velocity_sensitivity: NormalizedValue,
    pub time_scale: EnvelopeTimeScale,
    pub attack_curve: BipolarValue,
    pub decay_curve: BipolarValue,
    pub release_curve: BipolarValue,
}

impl EnvelopeShaping {
    /// Unscaled linear envelope shaping (bit-for-bit ADR-0042 behaviour).
    pub const LINEAR: Self = Self {
        time_scale: EnvelopeTimeScale::UNITY,
        attack_curve: BipolarValue::ZERO,
        decay_curve: BipolarValue::ZERO,
        release_curve: BipolarValue::ZERO,
    };

    /// Shape normalized segment progress `t` in `[0, 1]` under ADR-0105:
    /// - `curve == 0.0`: `t` (linear)
    /// - `curve > 0.0`: `t^(1 + 4 * curve)` (convex progress: slow start, fast finish)
    /// - `curve < 0.0`: `1 - (1 - t)^(1 + 4 * |curve|)` (concave progress: fast start, slow finish)
    #[inline]
    #[must_use]
    pub(crate) fn shape_progress(t: f32, curve: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let c = curve.clamp(-1.0, 1.0);
        if c > 0.0 {
            t.powf(1.0 + 4.0 * c)
        } else if c < 0.0 {
            1.0 - (1.0 - t).powf(1.0 + 4.0 * (-c))
        } else {
            t
        }
    }

    /// Evaluate an envelope segment at `remaining` of `total` frames.
    ///
    /// When `curve == 0.0`, uses the exact ADR-0042 linear formula
    /// `target + remaining * step` so unshaped envelopes are bit-for-bit identical.
    #[inline]
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn segment_level(
        start: f32,
        target: f32,
        step: f32,
        remaining: SegmentFrames,
        total: SegmentFrames,
        curve: f32,
    ) -> f32 {
        if curve == 0.0 {
            target + remaining.get() as f32 * step
        } else if remaining.is_finished() || total.is_finished() {
            target
        } else if remaining == total {
            start
        } else {
            let elapsed = total.get().saturating_sub(remaining.get());
            let t = (elapsed as f32) / (total.get() as f32);
            start + (target - start) * Self::shape_progress(t, curve)
        }
    }
}

impl Default for EnvelopeShaping {
    fn default() -> Self {
        Self::LINEAR
    }
}
