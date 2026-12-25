//! Real-time per-voice pitch articulation evaluation (glide + vibrato).
//!
//! Scanned by `tests/render_loop_purity.rs` (`REGION`): allocation-free, lock-free,
//! I/O-free, and panic-free.

use super::{PreparedVoiceArticulation, VibratoShape};

/// Per-sample voice pitch articulation delivered from the renderer to pitched kernels
/// and voice filters via `NodeIo`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct VoicePitchSample {
    /// Multiplicative pitch ratio `2^(glide_st / 12)` when explicit per-note glide overrides
    /// instrument/oscillator portamento (`> 0.0`), or `0.0` when instrument/oscillator
    /// portamento remains in charge.
    pub glide_ratio: f32,
    /// Multiplicative post-glide vibrato ratio `2^(vibrato_st / 12)` (`1.0` when inactive).
    pub vibrato_ratio: f32,
    /// Explicit glide offset in semitones for fractional filter key tracking (`0.0` when
    /// no explicit glide offset is active).
    pub filter_glide_semitones: f32,
}

impl Default for VoicePitchSample {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl VoicePitchSample {
    /// Inactive articulation: use instrument/oscillator glide, unity vibrato, zero filter offset.
    pub const IDENTITY: Self = Self {
        glide_ratio: 0.0,
        vibrato_ratio: 1.0,
        filter_glide_semitones: 0.0,
    };
}

/// Renderer-owned per-voice articulation state, updated at exact note-on / legato / reset
/// offsets and advanced once per base-rate sample.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[must_use]
pub struct VoiceArticulationState {
    glide_from_semitones: f32,
    glide_duration_frames: u32,
    glide_elapsed: u32,
    vibrato_depth_semitones: f32,
    vibrato_rate_hz: f32,
    vibrato_fade_frames: u32,
    vibrato_elapsed: u64,
    vibrato_phase: f64,
    override_glide: bool,
    stepped: bool,
    vibrato_shape: VibratoShape,
}

impl VoiceArticulationState {
    /// Activate a prepared articulation at a note attack or legato successor.
    /// Plain notes (`art.is_none()`) clear any prior glide and vibrato cleanly.
    #[inline]
    pub fn activate(&mut self, art: PreparedVoiceArticulation) {
        self.glide_from_semitones = art.glide_from_semitones;
        self.glide_duration_frames = art.glide_duration_frames;
        self.glide_elapsed = 0;
        self.vibrato_depth_semitones = art.vibrato_depth_semitones;
        self.vibrato_rate_hz = art.vibrato_rate_hz;
        self.vibrato_fade_frames = art.vibrato_fade_frames;
        self.vibrato_elapsed = 0;
        self.vibrato_phase = 0.0;
        self.override_glide = art.override_glide;
        self.stepped = art.stepped;
        self.vibrato_shape = art.vibrato_shape;
    }

    /// Clear articulation state on voice reset or plain note onset.
    #[inline]
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Whether this voice currently carries an explicit glide override or active vibrato.
    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.override_glide || self.vibrato_depth_semitones != 0.0
    }

    /// Evaluate the current sample's articulation and advance the voice clock by one base-rate sample.
    #[inline]
    pub fn next_sample(&mut self, sample_rate_hz: f64) -> VoicePitchSample {
        let (glide_ratio, filter_glide_semitones) = if self.override_glide {
            if self.glide_elapsed < self.glide_duration_frames {
                let raw = f64::from(self.glide_from_semitones)
                    * (1.0 - f64::from(self.glide_elapsed) / f64::from(self.glide_duration_frames));
                let g = if self.stepped && self.glide_elapsed > 0 {
                    raw.round()
                } else {
                    raw
                };
                self.glide_elapsed = self.glide_elapsed.saturating_add(1);
                #[allow(clippy::cast_possible_truncation)]
                let ratio = (g / 12.0).exp2() as f32;
                #[allow(clippy::cast_possible_truncation)]
                let filter_st = g as f32;
                (
                    if ratio.is_finite() && ratio > 0.0 {
                        ratio
                    } else {
                        1.0
                    },
                    if filter_st.is_finite() {
                        filter_st
                    } else {
                        0.0
                    },
                )
            } else {
                (1.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };

        let vibrato_ratio = if self.vibrato_depth_semitones != 0.0 && sample_rate_hz > 0.0 {
            let fade = if self.vibrato_fade_frames > 0 {
                #[allow(clippy::cast_precision_loss)]
                let ratio = (self.vibrato_elapsed as f64) / f64::from(self.vibrato_fade_frames);
                ratio.min(1.0)
            } else {
                1.0
            };
            let p = self.vibrato_phase;
            let wave = match self.vibrato_shape {
                VibratoShape::Sine => (p * std::f64::consts::TAU).sin(),
                VibratoShape::Triangle => {
                    if p < 0.5 {
                        4.0 * p - 1.0
                    } else {
                        3.0 - 4.0 * p
                    }
                }
                VibratoShape::Square => {
                    if p < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                VibratoShape::Saw => 2.0 * p - 1.0,
            };
            let dt = f64::from(self.vibrato_rate_hz) / sample_rate_hz;
            if dt.is_finite() && dt > 0.0 {
                let next_p = self.vibrato_phase + dt;
                self.vibrato_phase = next_p - next_p.floor();
            }
            self.vibrato_elapsed = self.vibrato_elapsed.saturating_add(1);
            let st = f64::from(self.vibrato_depth_semitones) * wave * fade;
            #[allow(clippy::cast_possible_truncation)]
            let ratio = (st / 12.0).exp2() as f32;
            if ratio.is_finite() && ratio > 0.0 {
                ratio
            } else {
                1.0
            }
        } else {
            1.0
        };

        VoicePitchSample {
            glide_ratio,
            vibrato_ratio,
            filter_glide_semitones,
        }
    }
}
