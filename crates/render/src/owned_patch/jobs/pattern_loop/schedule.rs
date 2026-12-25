//! Compiles sequenced and overlay notes into timed edges.
mod compile;
use super::*;
pub(super) use compile::{ScheduleContext, compile_overlay_only_schedule, compile_schedule};

/// Stable identifier for a temporary take overlay layered over pattern playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct OverlayTakeId(NonZeroU64);

impl OverlayTakeId {
    pub fn try_new(value: u64) -> Result<Self, JobError> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or_else(|| preparation("Overlay take ID must be nonzero"))
    }

    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}

/// Validated non-zero MIDI 1 7-bit velocity byte (`1..=127`).
///
/// MIDI 1 reserves velocity byte `0` for `NoteOff`. Normalized authored velocities
/// strictly above `0.0` are explicitly quantized to `1..=127` with floor `1` so very
/// soft authored notes remain audible rather than turning into synthetic note-offs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub(super) struct MidiVelocityByte(u8);

impl MidiVelocityByte {
    pub(super) fn from_note_velocity(velocity: NoteVelocity) -> Option<Self> {
        let normalized = velocity.as_unit().as_normalized().as_f32();
        if normalized <= 0.0 || !normalized.is_finite() {
            return None;
        }
        // Proven in 1.0..=127.0 after `.round().clamp(1.0, 127.0)`.
        #[allow(clippy::cast_possible_truncation)]
        let byte = (normalized * 127.0).round().clamp(1.0, 127.0) as u8;
        Some(Self(byte))
    }

    pub(super) const fn as_u8(self) -> u8 {
        self.0
    }
}

/// Temporary note overlay layered over pattern playback before atomic project commit.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct OverlayNote {
    pub start: ClipTick,
    pub duration: TickSpan,
    pub pitch: MidiNote,
    pub velocity: NoteVelocity,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct CompiledInterval {
    pub(super) occurrence: Option<LogicalNoteOccurrence>,
    pub(super) overlay_id: Option<OverlayTakeId>,
    pub(super) mapped_key: MidiNote,
    pub(super) start_frame: FrameCount,
    pub(super) end_frame: FrameCount,
    pub(super) velocity: MidiVelocityByte,
    pub(super) articulation: NoteArticulation,
    pub(super) tie_order: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ScheduledEdge {
    pub(super) frame: FrameCount,
    pub(super) is_note_on: bool,
    pub(super) mapped_key: MidiNote,
    pub(super) start_frame: FrameCount,
    pub(super) end_frame: FrameCount,
    pub(super) velocity: MidiVelocityByte,
    pub(super) articulation: NoteArticulation,
    pub(super) tie_order: usize,
}

/// Canonical bitwise fingerprint of [`NoteArticulation`] for deterministic change comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ArticulationKey {
    pub(super) legato: bool,
    pub(super) glide: Option<(u8, u32, u32, u8)>,
    pub(super) vibrato: Option<(u32, u32, u32, u8)>,
}

impl ArticulationKey {
    pub(super) fn from_articulation(articulation: NoteArticulation) -> Self {
        let glide = articulation.glide.map(|g| {
            let (kind, from_bits) = match g.from() {
                GlideSource::Relative(st) => (0u8, canonical_f32_bits(st.as_f32())),
                GlideSource::Key(key) => (1u8, u32::from(key.as_u8())),
            };
            let interp = match g.interpolation() {
                GlideInterpolation::Continuous => 0u8,
                GlideInterpolation::Stepped => 1u8,
            };
            (
                kind,
                from_bits,
                canonical_f32_bits(g.duration().as_f32()),
                interp,
            )
        });
        let vibrato = articulation.vibrato.map(|v| {
            let shape = match v.shape() {
                VibratoShape::Sine => 0u8,
                VibratoShape::Triangle => 1u8,
                VibratoShape::Square => 2u8,
                VibratoShape::Saw => 3u8,
            };
            (
                canonical_f32_bits(v.depth().as_f32()),
                canonical_f32_bits(v.rate().as_f32()),
                canonical_f32_bits(v.fade_in().as_f32()),
                shape,
            )
        });
        Self {
            legato: articulation.legato,
            glide,
            vibrato,
        }
    }
}

fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0f32.to_bits()
    } else {
        value.to_bits()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SoundingSeqNote {
    pub(super) onset_id: AuditionId,
    pub(super) mapped_key: MidiNote,
    pub(super) start_frame: FrameCount,
    pub(super) end_frame: FrameCount,
}

pub(super) struct CompiledSchedule {
    pub(super) intervals: Vec<CompiledInterval>,
    pub(super) edges: Vec<ScheduledEdge>,
    pub(super) diagnostics: Vec<PatternPlaybackDiagnostic>,
}

pub(super) fn mapped_key_for_note(
    key: MidiNote,
    range: KeyRange,
    transpose: Semitones,
    tuning: &perty_engine::tuning::PreparedTuning,
    rate: DeviceSampleRate,
    note_id: Option<NoteId>,
) -> Result<MidiNote, PatternPlaybackDiagnostic> {
    if !range.holds(key) {
        return Err(PatternPlaybackDiagnostic::KeyOutsideInstrumentRange {
            note: note_id,
            pitch: key,
        });
    }
    let Some(mapped) = sources::transpose_note(key, transpose) else {
        return Err(PatternPlaybackDiagnostic::TransposedKeyOutOfRange {
            note: note_id,
            pitch: key,
        });
    };
    if tuning.frequency_of(mapped).as_f32() >= rate.as_f32() / 2.0 {
        return Err(PatternPlaybackDiagnostic::PitchReachesNyquist {
            note: note_id,
            pitch: mapped,
        });
    }
    Ok(mapped)
}

fn origin_note_id(origin: NoteOrigin) -> Option<NoteId> {
    match origin {
        NoteOrigin::Authored(id) => Some(id),
        NoteOrigin::Generated { .. } => None,
    }
}
