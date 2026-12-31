//! Per-sample log-frequency pitch glide (portamento) for native V2 voice nodes
//! (ADR-0104 Stage 7).
//!
//! One-pole exponential low-pass in log2-frequency space so portamento moves at a
//! perceptually uniform rate in octaves/semitones per second, independent of host
//! callback block size (`SOUND-INV-001`).
//!
//! State stores `remaining_log2 = current_log2 - target_log2` decaying multiplicatively
//! toward `0.0` (`remaining_log2 *= decay` with `decay = exp(-1 / (tau * fs))`) so long
//! glide durations (e.g. 2 s at 48 kHz) never stall on `f64` ULP rounding near
//! `current_log2 ≈ 8..14` before reaching the `1e-11` settle threshold.

use crate::quantities::Hertz;

/// Precomputed per-sample exponential decay factor (`0.0` = instant snap when
/// `glide_time == 0`, approaching `1.0` for arbitrarily long glides).
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct PreparedPitchGlide {
    decay: f64,
}

impl PreparedPitchGlide {
    /// Instant snap (zero glide duration — bit-identical fast path).
    pub(crate) const SNAP: Self = Self { decay: 0.0 };

    /// Construct from a validated per-sample decay factor in `[0.0, 1.0]`.
    pub(crate) fn try_from_decay(decay: f64) -> Option<Self> {
        (decay.is_finite() && (0.0..=1.0).contains(&decay)).then_some(Self { decay })
    }

    /// Whether this glide snaps immediately (`glide_time == 0`).
    #[must_use]
    pub const fn is_snap(self) -> bool {
        self.decay <= 0.0
    }

    /// Per-sample one-pole decay factor `exp(-1 / (tau * fs))` in `[0.0, 1.0]`.
    #[must_use]
    pub const fn decay(self) -> f64 {
        self.decay
    }
}

/// Per-voice mutable portamento state.
///
/// Lifecycle:
/// - Fresh or reset (`ControlIndex::RESET`) state is uninitialized, so the first
///   positive pitched note **snaps** immediately to its target frequency.
/// - Subsequent positive pitch updates on the same voice instance glide smoothly in
///   log2-frequency space from the current instantaneous pitch toward the new target,
///   settling cleanly to exact `target_hz` once `|remaining_log2| < 1e-11`.
/// - A non-positive pitch (`<= 0 Hz`) lies outside the positive log-frequency domain:
///   it clears `initialized` and passes through as `fallback` without gliding, and the
///   next positive pitch snaps cleanly as a new glide origin.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct PitchGlideState {
    remaining_log2: f64,
    target_log2: f64,
    target_hz: Hertz,
    current_hz: Hertz,
    initialized: bool,
    explicit_synced: bool,
}

impl Default for PitchGlideState {
    fn default() -> Self {
        Self {
            remaining_log2: 0.0,
            target_log2: 0.0,
            target_hz: Hertz::A4,
            current_hz: Hertz::A4,
            initialized: false,
            explicit_synced: false,
        }
    }
}

impl PitchGlideState {
    /// Set the target frequency from a note pitch update (`SAMPLER_PITCH`).
    ///
    /// If the smoother is uninitialized (first note after construction,
    /// `ControlIndex::RESET`, or a prior non-positive pitch) or `glide.is_snap()`,
    /// snaps immediately to `target`.
    #[inline]
    pub(crate) fn set_target(&mut self, target: Hertz, glide: PreparedPitchGlide) {
        let hz = target.as_f32();
        self.target_hz = target;
        if !hz.is_finite() || hz <= 0.0 {
            self.remaining_log2 = 0.0;
            self.current_hz = target;
            self.initialized = false;
            self.explicit_synced = false;
            return;
        }
        if glide.is_snap() {
            self.remaining_log2 = 0.0;
            self.current_hz = target;
            self.initialized = true;
            // A glide switched on later starts from here.
            self.explicit_synced = true;
            return;
        }
        let new_log2 = f64::from(hz).log2();
        if !self.initialized {
            self.target_log2 = new_log2;
            self.remaining_log2 = 0.0;
            self.current_hz = target;
            self.initialized = true;
            self.explicit_synced = false;
        } else {
            let current_log2 = if self.explicit_synced {
                self.explicit_synced = false;
                let cur = self.current_hz.as_f32();
                if cur.is_finite() && cur > 0.0 {
                    f64::from(cur).log2()
                } else {
                    new_log2
                }
            } else {
                self.target_log2 + self.remaining_log2
            };
            self.target_log2 = new_log2;
            self.remaining_log2 = current_log2 - new_log2;
        }
    }

    /// Last positive target frequency received via [`Self::set_target`].
    #[inline]
    pub(crate) const fn target_hz(&self) -> Hertz {
        self.target_hz
    }

    /// Keep the smoother synchronized to an explicit per-note glide's instantaneous
    /// unvibrated pitch without overwriting [`Self::target_hz`] or calling `log2`.
    #[inline]
    fn sync_explicit(&mut self, hz: Hertz) {
        self.current_hz = hz;
        self.remaining_log2 = 0.0;
        self.initialized = true;
        self.explicit_synced = true;
    }

    /// Instantaneous frequency without advancing the smoother, applying per-note articulation.
    #[inline]
    pub(crate) fn current_hz_articulated(
        &self,
        fallback: Hertz,
        glide: PreparedPitchGlide,
        articulation: Option<crate::articulation::VoicePitchSample>,
    ) -> Hertz {
        let Some(art) = articulation else {
            return self.current_hz(fallback, glide);
        };
        let unvibrated = if art.glide_ratio > 0.0 {
            Hertz::new(fallback.as_f32() * art.glide_ratio).unwrap_or(fallback)
        } else {
            self.current_hz(fallback, glide)
        };
        if art.vibrato_ratio == 1.0 {
            unvibrated
        } else {
            Hertz::new(unvibrated.as_f32() * art.vibrato_ratio).unwrap_or(unvibrated)
        }
    }

    /// Advance one sample with optional per-note glide override and post-glide vibrato.
    ///
    /// When `articulation` is `None`, takes the exact bit-identical [`Self::next_sample`] path.
    #[inline]
    pub(crate) fn next_sample_articulated(
        &mut self,
        fallback: Hertz,
        glide: PreparedPitchGlide,
        articulation: Option<crate::articulation::VoicePitchSample>,
    ) -> Hertz {
        let Some(art) = articulation else {
            return self.next_sample(fallback, glide);
        };
        let unvibrated = if art.glide_ratio > 0.0 {
            let hz = Hertz::new(fallback.as_f32() * art.glide_ratio).unwrap_or(fallback);
            self.sync_explicit(hz);
            hz
        } else {
            self.next_sample(fallback, glide)
        };
        if art.vibrato_ratio == 1.0 {
            unvibrated
        } else {
            Hertz::new(unvibrated.as_f32() * art.vibrato_ratio).unwrap_or(unvibrated)
        }
    }

    /// Instantaneous frequency without advancing the smoother.
    ///
    /// Returns `fallback` when uninitialized or `glide.is_snap()`.
    #[inline]
    pub(crate) fn current_hz(&self, fallback: Hertz, glide: PreparedPitchGlide) -> Hertz {
        if glide.is_snap() || !self.initialized {
            return fallback;
        }
        self.current_hz
    }

    /// Whether a positive pitch has been received since construction, `ControlIndex::RESET`,
    /// or a non-positive pitch event.
    #[inline]
    #[must_use]
    pub(crate) const fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Whether advancing the glide smoother leaves pitch and glide state unchanged.
    ///
    /// Without a glide the pitch has arrived. That ends one that was on its way when the
    /// setting changed, so that a glide switched on again starts from here.
    #[inline]
    #[must_use]
    pub(crate) fn is_settled(&mut self, glide: PreparedPitchGlide) -> bool {
        self.end_without(glide);
        glide.is_snap() || !self.initialized || self.remaining_log2 == 0.0
    }

    #[inline]
    fn end_without(&mut self, glide: PreparedPitchGlide) {
        if self.remaining_log2 != 0.0 && glide.is_snap() {
            self.remaining_log2 = 0.0;
            self.current_hz = self.target_hz;
        }
    }

    /// Advance one sample toward the current target and return the instantaneous frequency.
    ///
    /// When `glide.is_snap()` (`glide_time == 0`) or uninitialized (before any positive
    /// `SAMPLER_PITCH` arrives), returns `fallback` unchanged with zero transcendental
    /// arithmetic (bit-identical fast path).
    #[inline]
    pub(crate) fn next_sample(&mut self, fallback: Hertz, glide: PreparedPitchGlide) -> Hertz {
        self.end_without(glide);
        if glide.is_snap() || !self.initialized {
            return fallback;
        }
        if self.remaining_log2.abs() < 1e-11 {
            self.remaining_log2 = 0.0;
            self.current_hz = self.target_hz;
            return self.target_hz;
        }
        self.remaining_log2 *= glide.decay();
        if self.remaining_log2.abs() < 1e-11 {
            self.remaining_log2 = 0.0;
            self.current_hz = self.target_hz;
            return self.target_hz;
        }
        let current_log2 = self.target_log2 + self.remaining_log2;
        // `current_log2` lies between two finite positive `f32` log2 values.
        #[allow(clippy::cast_possible_truncation)]
        let raw = current_log2.exp2() as f32;
        let resolved = Hertz::new(raw).unwrap_or(self.target_hz);
        self.current_hz = resolved;
        resolved
    }

    /// Whether a glide is under way, also when the setting has gone since it began.
    #[inline]
    pub(crate) fn is_moving(&self) -> bool {
        self.remaining_log2 != 0.0
    }

    /// Whether the smoother is actively gliding toward its target.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_gliding(&self, glide: PreparedPitchGlide) -> bool {
        !glide.is_snap() && self.initialized && self.remaining_log2.abs() >= 1e-11
    }
}
