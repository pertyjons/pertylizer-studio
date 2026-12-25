//! Instrument-neutral authored notes. Editor lanes and occurrence identity are
//! deliberately separate; saved Note Grid configuration remains unfinished.

#[path = "snapshot_storage/notes.rs"]
mod snapshot_backing;

use perty_core::MidiNote;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    identity::{GraphId, NoteId},
    sampling::UnitValue,
    schema::required_option,
    values::{LinearGain, ModulationRate, NoteTime, PitchOffset},
};

/// Position relative to a clip's origin, at 960 ticks per quarter note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ClipTick(u64);
impl ClipTick {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Musical duration. Zero is meaningful for explicit zero-length notes and
/// placement overrides; it is distinct from an absent duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct TickSpan(u64);
impl TickSpan {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Note velocity is a normalized authored value, not sampling-zone selection.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct NoteVelocity(UnitValue);
impl NoteVelocity {
    pub const fn new(value: UnitValue) -> Self {
        Self(value)
    }
    pub const fn as_unit(self) -> UnitValue {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GlideFrom {
    Semitones(PitchOffset),
    Pitch(#[serde(with = "crate::units_serde::midi_note")] MidiNote),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlideInterpolation {
    Continuous,
    Stepped,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteGlide {
    pub from: GlideFrom,
    pub time: NoteTime,
    pub interpolation: GlideInterpolation,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VibratoShape {
    Sine,
    Triangle,
    Square,
    Saw,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vibrato {
    pub depth: PitchOffset,
    pub rate: ModulationRate,
    pub delay: NoteTime,
    pub shape: VibratoShape,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteExpression {
    #[serde(deserialize_with = "required_option")]
    pub vibrato: Option<Vibrato>,
    #[serde(deserialize_with = "required_option")]
    pub accent: Option<LinearGain>,
    #[serde(deserialize_with = "required_option")]
    pub gate: Option<UnitValue>,
    pub ghost: bool,
    #[serde(deserialize_with = "required_option")]
    pub probability: Option<UnitValue>,
}
impl NoteExpression {
    fn is_empty(&self) -> bool {
        self.vibrato.is_none()
            && self.accent.is_none()
            && self.gate.is_none()
            && !self.ghost
            && self.probability.is_none()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrnamentSpacing {
    Even,
    Accelerate,
    Decelerate,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrnamentDynamics {
    Flat,
    Crescendo,
    Decrescendo,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrnamentPlacement {
    LeadIn,
    OnBeat,
}

/// Counts zero and one retain V1's authored no-op ornament intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct OrnamentHitCount(u32);
impl OrnamentHitCount {
    pub const fn new(value: u32) -> Self {
        Self(value)
    }
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ornament {
    pub count: OrnamentHitCount,
    /// Raw authored spacing. Zero retains V1's minimum-one-tick meaning during
    /// expansion; serialization preserves the stored zero instead of rewriting it.
    pub spacing: TickSpan,
    pub spacing_curve: OrnamentSpacing,
    pub dynamics: OrnamentDynamics,
    pub placement: OrnamentPlacement,
    pub pitch_offset: PitchOffset,
    pub grace_gate: UnitValue,
}

/// Unvalidated boundary data; a containing pattern must validate each note.
/// Hidden onsets beyond a pattern's current length are retained, not clipped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub id: NoteId,
    pub start: ClipTick,
    #[serde(deserialize_with = "required_option")]
    pub duration: Option<TickSpan>,
    #[serde(with = "crate::units_serde::midi_note")]
    pub pitch: MidiNote,
    pub velocity: NoteVelocity,
    pub legato: bool,
    #[serde(deserialize_with = "required_option")]
    pub glide: Option<NoteGlide>,
    #[serde(deserialize_with = "required_option")]
    pub expression: Option<NoteExpression>,
    #[serde(deserialize_with = "required_option")]
    pub ornament: Option<Ornament>,
    #[serde(deserialize_with = "required_option")]
    pub note_graph: Option<GraphId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum NoteError {
    #[error("note end exceeds the clip-relative time domain")]
    EndOverflow,
    #[error("empty note expression must be represented by null")]
    EmptyExpression,
    #[error("ornament figure span exceeds the relative musical-time domain")]
    OrnamentOverflow,
}
impl Note {
    /// Checks authored semantics without renderer admission or length clipping.
    pub fn validate(&self) -> Result<(), NoteError> {
        if self
            .duration
            .is_some_and(|duration| self.start.0.checked_add(duration.0).is_none())
        {
            return Err(NoteError::EndOverflow);
        }
        if let Some(ornament) = &self.ornament {
            let _span = ornament.checked_span()?;
        }
        if self
            .expression
            .as_ref()
            .is_some_and(NoteExpression::is_empty)
        {
            return Err(NoteError::EmptyExpression);
        }
        Ok(())
    }
}

impl Ornament {
    /// Nominal figure span before curve rounding and onset deduplication. Zero
    /// spacing means one tick, as in V1; counts zero/one describe no figure.
    /// The future event compiler must retain strictly increasing hit onsets,
    /// check anchor/placement arithmetic and qualify boundary/fidelity behavior.
    pub fn checked_span(&self) -> Result<TickSpan, NoteError> {
        let count = self.count.as_u32();
        if count <= 1 {
            return Ok(TickSpan::new(0));
        }
        u64::from(count - 1)
            .checked_mul(self.spacing.as_u64().max(1))
            .map(TickSpan::new)
            .ok_or(NoteError::OrnamentOverflow)
    }
}
