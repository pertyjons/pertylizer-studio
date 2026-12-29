//! Engine-owned per-note articulation intents and prepared voice pitch state.
//!
//! Covers per-note `legato`, explicit per-note `glide` (`Continuous` / `Stepped`,
//! relative semitones or tuned source key), and per-note `vibrato` (`Sine`,
//! `Triangle`, `Square`, `Saw` with linear fade-in). Cold validation and
//! preparation live here; real-time per-sample evaluation lives in `hot`.

pub(crate) mod hot;

pub use hot::{VoiceArticulationState, VoicePitchSample};

use crate::{
    quantities::{Hertz, MidiNote, SampleRate, Seconds, Semitones},
    tuning::PreparedTuning,
};
use thiserror::Error;

/// Maximum absolute per-note glide excursion in semitones (8 octaves).
pub const MAX_GLIDE_SEMITONES: f32 = 96.0;
/// Maximum per-note glide duration in seconds.
pub const MAX_GLIDE_SECONDS: f32 = 60.0;
/// Maximum absolute per-note vibrato depth in semitones (4 octaves).
pub const MAX_VIBRATO_SEMITONES: f32 = 48.0;
/// Maximum per-note vibrato LFO rate in hertz.
pub const MAX_VIBRATO_RATE_HZ: f32 = 100.0;
/// Maximum per-note vibrato fade-in duration in seconds.
pub const MAX_VIBRATO_FADE_SECONDS: f32 = 60.0;

/// Validation error for per-note articulation intents and preparation.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum ArticulationError {
    /// A glide semitone offset is non-finite or outside `[-MAX_GLIDE_SEMITONES, MAX_GLIDE_SEMITONES]`.
    #[error(
        "per-note glide offset {semitones} st exceeds supported range +/-{MAX_GLIDE_SEMITONES} st"
    )]
    GlideOffsetOutOfRange { semitones: f32 },
    /// A glide duration is non-finite, negative, or exceeds `MAX_GLIDE_SECONDS`.
    #[error(
        "per-note glide duration {seconds} s exceeds supported range 0..={MAX_GLIDE_SECONDS} s"
    )]
    GlideDurationOutOfRange { seconds: f32 },
    /// A vibrato depth is non-finite or outside `[-MAX_VIBRATO_SEMITONES, MAX_VIBRATO_SEMITONES]`.
    #[error(
        "per-note vibrato depth {semitones} st exceeds supported range +/-{MAX_VIBRATO_SEMITONES} st"
    )]
    VibratoDepthOutOfRange { semitones: f32 },
    /// A vibrato rate is non-finite, negative, or exceeds `MAX_VIBRATO_RATE_HZ`.
    #[error("per-note vibrato rate {hz} Hz exceeds supported range 0..={MAX_VIBRATO_RATE_HZ} Hz")]
    VibratoRateOutOfRange { hz: f32 },
    /// A vibrato fade-in duration is non-finite, negative, or exceeds `MAX_VIBRATO_FADE_SECONDS`.
    #[error(
        "per-note vibrato fade-in {seconds} s exceeds supported range 0..={MAX_VIBRATO_FADE_SECONDS} s"
    )]
    VibratoFadeOutOfRange { seconds: f32 },
    /// An absolute-key glide targets a note slot with no scope tuning table.
    #[error("absolute-key per-note glide requires a pitched scope tuning")]
    UnpitchedGlideSource,
    /// Tuned source or target frequency is non-positive or non-finite.
    #[error("tuned frequencies for per-note glide are non-positive or non-finite")]
    InvalidGlideFrequencies,
    /// Converted duration frame count overflows `u32`.
    #[error("per-note articulation duration overflows frame counter")]
    DurationFrameOverflow,
}

/// Source pitch for an explicit per-note glide.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum GlideSource {
    /// Signed semitone offset relative to the note's final tuned target pitch.
    Relative(Semitones),
    /// Authored keyboard key resolved through the same scope tuning as the target.
    Key(MidiNote),
}

/// Trajectory shape for an explicit per-note glide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub enum GlideInterpolation {
    /// Linear in musical pitch (exponential in frequency).
    #[default]
    Continuous,
    /// Chromatic glissando quantized to whole semitones relative to target.
    Stepped,
}

/// Validated per-note glide intent.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct NoteGlideIntent {
    from: GlideSource,
    duration: Seconds,
    interpolation: GlideInterpolation,
}

impl NoteGlideIntent {
    /// Construct a validated per-note glide intent.
    pub fn new(
        from: GlideSource,
        duration: Seconds,
        interpolation: GlideInterpolation,
    ) -> Result<Self, ArticulationError> {
        if let GlideSource::Relative(offset) = from {
            let st = offset.as_f32();
            if !st.is_finite() || st.abs() > MAX_GLIDE_SEMITONES {
                return Err(ArticulationError::GlideOffsetOutOfRange { semitones: st });
            }
        }
        let secs = duration.as_f32();
        if !secs.is_finite() || !(0.0..=MAX_GLIDE_SECONDS).contains(&secs) {
            return Err(ArticulationError::GlideDurationOutOfRange { seconds: secs });
        }
        Ok(Self {
            from,
            duration,
            interpolation,
        })
    }

    /// Glide source endpoint.
    pub const fn from(self) -> GlideSource {
        self.from
    }

    /// Glide duration in seconds (`0.0` snaps immediately while still overriding instrument glide).
    pub const fn duration(self) -> Seconds {
        self.duration
    }

    /// Continuous portamento vs chromatic stepped glissando.
    pub const fn interpolation(self) -> GlideInterpolation {
        self.interpolation
    }
}

/// Bipolar LFO waveform for per-note vibrato.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub enum VibratoShape {
    #[default]
    Sine,
    Triangle,
    Square,
    Saw,
}

/// Validated per-note vibrato intent.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct NoteVibratoIntent {
    depth: Semitones,
    rate: Hertz,
    fade_in: Seconds,
    shape: VibratoShape,
}

impl NoteVibratoIntent {
    /// Construct a validated per-note vibrato intent.
    pub fn new(
        depth: Semitones,
        rate: Hertz,
        fade_in: Seconds,
        shape: VibratoShape,
    ) -> Result<Self, ArticulationError> {
        let st = depth.as_f32();
        if !st.is_finite() || st.abs() > MAX_VIBRATO_SEMITONES {
            return Err(ArticulationError::VibratoDepthOutOfRange { semitones: st });
        }
        let hz = rate.as_f32();
        if !hz.is_finite() || !(0.0..=MAX_VIBRATO_RATE_HZ).contains(&hz) {
            return Err(ArticulationError::VibratoRateOutOfRange { hz });
        }
        let secs = fade_in.as_f32();
        if !secs.is_finite() || !(0.0..=MAX_VIBRATO_FADE_SECONDS).contains(&secs) {
            return Err(ArticulationError::VibratoFadeOutOfRange { seconds: secs });
        }
        Ok(Self {
            depth,
            rate,
            fade_in,
            shape,
        })
    }

    /// Signed peak pitch deviation in semitones.
    pub const fn depth(self) -> Semitones {
        self.depth
    }

    /// Vibrato LFO frequency in hertz.
    pub const fn rate(self) -> Hertz {
        self.rate
    }

    /// Linear fade-in duration in seconds (`0.0` reaches full depth immediately).
    pub const fn fade_in(self) -> Seconds {
        self.fade_in
    }

    /// LFO waveform shape.
    pub const fn shape(self) -> VibratoShape {
        self.shape
    }
}

/// One of the note lanes that share an instrument's voices, such as one track of several.
///
/// The lane travels with the note, so each voice knows which lane it plays for and a
/// [`crate::ir::IrNodeKind::LaneGate`] can let through the voices of one lane only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct NoteLane(u16);

impl NoteLane {
    /// The lane of every note that names none.
    pub const FIRST: Self = Self(0);

    pub const fn new(index: u16) -> Self {
        Self(index)
    }

    /// The lane as the normalized magnitude a note writes. Distinct for every lane.
    pub(crate) fn as_f32(self) -> f32 {
        f32::from(self.0) / f32::from(u16::MAX)
    }
}

/// Complete engine-domain per-note articulation intent attached to a projected note target.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[must_use]
pub struct NoteArticulation {
    /// Request phrase continuation onto an eligible predecessor without retriggering envelopes.
    pub legato: bool,
    /// Optional explicit per-note pitch glide (overrides instrument/oscillator glide when present).
    pub glide: Option<NoteGlideIntent>,
    /// Optional per-note additive pitch vibrato (applied post-glide).
    pub vibrato: Option<NoteVibratoIntent>,
    /// Which lane of a shared instrument the note belongs to.
    pub lane: NoteLane,
}

impl NoteArticulation {
    /// Plain note with no per-note legato, glide, or vibrato.
    pub const NONE: Self = Self {
        legato: false,
        glide: None,
        vibrato: None,
        lane: NoteLane::FIRST,
    };
}

/// Compact, `Copy`, audio-thread-ready articulation coefficients carried on note-on and
/// legato repitch events.
///
/// Resolved once off-thread against the note's scope tuning and sample rate so the audio
/// thread never touches tuning tables, project types, or fallible conversions.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct PreparedVoiceArticulation {
    pub(crate) glide_from_semitones: f32,
    pub(crate) glide_duration_frames: u32,
    pub(crate) vibrato_depth_semitones: f32,
    pub(crate) vibrato_rate_hz: f32,
    pub(crate) vibrato_fade_frames: u32,
    pub(crate) override_glide: bool,
    pub(crate) stepped: bool,
    pub(crate) vibrato_shape: VibratoShape,
    pub(crate) lane: NoteLane,
}

impl Default for PreparedVoiceArticulation {
    fn default() -> Self {
        Self::NONE
    }
}

impl PreparedVoiceArticulation {
    /// Plain unarticulated note: use instrument/oscillator glide, no vibrato.
    pub const NONE: Self = Self {
        glide_from_semitones: 0.0,
        glide_duration_frames: 0,
        vibrato_depth_semitones: 0.0,
        vibrato_rate_hz: 0.0,
        vibrato_fade_frames: 0,
        override_glide: false,
        stepped: false,
        vibrato_shape: VibratoShape::Sine,
        lane: NoteLane::FIRST,
    };

    /// Whether this articulation has neither an explicit glide override nor active vibrato.
    #[must_use]
    pub const fn is_none(self) -> bool {
        !self.override_glide && self.vibrato_depth_semitones == 0.0
    }

    /// Resolve a validated [`NoteArticulation`] against the target key, optional scope tuning,
    /// and plan sample rate.
    pub fn prepare(
        intent: NoteArticulation,
        target_key: MidiNote,
        tuning: Option<&PreparedTuning>,
        sample_rate: SampleRate,
    ) -> Result<Self, ArticulationError> {
        let rate_hz = f64::from(sample_rate.as_f32());
        if !rate_hz.is_finite() || rate_hz <= 0.0 {
            return Err(ArticulationError::DurationFrameOverflow);
        }

        let (override_glide, stepped, glide_from_semitones, glide_duration_frames) =
            if let Some(glide) = intent.glide {
                let offset_st = match glide.from() {
                    GlideSource::Relative(st) => st.as_f32(),
                    GlideSource::Key(source_key) => {
                        let table = tuning.ok_or(ArticulationError::UnpitchedGlideSource)?;
                        let f_src = f64::from(table.frequency_of(source_key).as_f32());
                        let f_dst = f64::from(table.frequency_of(target_key).as_f32());
                        if !f_src.is_finite() || !f_dst.is_finite() || f_src <= 0.0 || f_dst <= 0.0
                        {
                            return Err(ArticulationError::InvalidGlideFrequencies);
                        }
                        let st = 12.0 * (f_src / f_dst).log2();
                        #[allow(clippy::cast_possible_truncation)]
                        let st_f32 = st as f32;
                        if !st_f32.is_finite() || st_f32.abs() > MAX_GLIDE_SEMITONES {
                            return Err(ArticulationError::GlideOffsetOutOfRange {
                                semitones: st_f32,
                            });
                        }
                        st_f32
                    }
                };
                let frames = seconds_to_frames(glide.duration(), rate_hz)?;
                (
                    true,
                    glide.interpolation() == GlideInterpolation::Stepped,
                    if frames == 0 { 0.0 } else { offset_st },
                    frames,
                )
            } else {
                (false, false, 0.0, 0)
            };

        let (vibrato_depth_semitones, vibrato_rate_hz, vibrato_fade_frames, vibrato_shape) =
            if let Some(vib) = intent.vibrato {
                let fade_frames = seconds_to_frames(vib.fade_in(), rate_hz)?;
                (
                    vib.depth().as_f32(),
                    vib.rate().as_f32(),
                    fade_frames,
                    vib.shape(),
                )
            } else {
                (0.0, 0.0, 0, VibratoShape::Sine)
            };

        Ok(Self {
            glide_from_semitones,
            glide_duration_frames,
            vibrato_depth_semitones,
            vibrato_rate_hz,
            vibrato_fade_frames,
            override_glide,
            stepped,
            vibrato_shape,
            lane: intent.lane,
        })
    }
}

fn seconds_to_frames(duration: Seconds, sample_rate_hz: f64) -> Result<u32, ArticulationError> {
    let raw = (f64::from(duration.as_f32()) * sample_rate_hz).round();
    if !raw.is_finite() || raw < 0.0 || raw > f64::from(u32::MAX) {
        return Err(ArticulationError::DurationFrameOverflow);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(raw as u32)
}

#[cfg(test)]
mod tests;
