//! Semantic field register shared by Note Grid and Mod Grid clients.
use crate::{
    authoring::parameter_fields::grid::GridSource,
    mod_grid::{ModGridConfig as Mod, ModTransportSource},
    note_grid::{
        ArpMode, ArpOctaves, ArpVelocity, ChordInversion, ChordMode, DelayRepeats, DelayTicks,
        EnvelopeTrigger, LfoShape, NoteGridConfig as Note, NoteLengthMode, NoteLengthScale,
        NoteLengthTicks, NoteRangePolicy, PitchClass, ScaleMask, StrumDirection,
        TransposeSemitones, VelocityMapMode,
    },
};

use crate::authoring::parameter_fields::FieldError;
use serde_json::Value;

/// Grid control semantics. Exact fields retain their complete native token.
#[derive(Debug, Clone)]
pub enum Domain {
    Step {
        minimum: i64,
        maximum: i64,
        unit: &'static str,
    },
    Switch,
    Options(Vec<Value>),
    Normalized,
    RelativeDepth,
    Float {
        minimum: f32,
        maximum: f32,
        unit: &'static str,
        logarithmic: bool,
    },
    Exact(Exact),
}

/// Fields written as a single native token, including structured values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exact {
    Ticks,
    Seed,
    Channel,
    ChordSelection,
    Reference,
    Steps,
    Intervals,
    Offsets,
    Rate,
    Name,
    Source,
}
fn choices<T: serde::Serialize>(items: &[T]) -> Result<Domain, FieldError> {
    Ok(Domain::Options(
        items
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<_, _>>()?,
    ))
}
pub fn domain(source: GridSource<'_>, key: &str) -> Result<Domain, FieldError> {
    use GridSource::{Mod as M, Note as N};
    let step = |maximum| Domain::Step {
        minimum: 0,
        maximum,
        unit: "",
    };
    Ok(match (source, key) {
        (N(Note::ScaleQuantize { .. } | Note::Chord { .. }), "root") => {
            step(i64::from(PitchClass::MAX))
        }
        (N(Note::ScaleQuantize { .. } | Note::Chord { .. }), "mask") => {
            step(i64::from(ScaleMask::MAX))
        }
        (N(Note::Chord { .. }), "direction") => {
            choices(&[StrumDirection::Up, StrumDirection::Down])?
        }
        (N(Note::Chord { .. }), "mode") => choices(&[ChordMode::Chromatic, ChordMode::Diatonic])?,
        (N(Note::Chord { .. }), "inversion") => Domain::Step {
            minimum: i64::from(ChordInversion::MIN),
            maximum: i64::from(ChordInversion::MAX),
            unit: "",
        },
        (N(Note::Chord { .. } | Note::Transpose { .. }), "out_of_range") => choices(&[
            NoteRangePolicy::Clamp,
            NoteRangePolicy::Drop,
            NoteRangePolicy::Fold,
        ])?,
        (N(Note::Transpose { .. }), "semitones") => Domain::Step {
            minimum: i64::from(TransposeSemitones::MIN),
            maximum: i64::from(TransposeSemitones::MAX),
            unit: "st",
        },
        (N(Note::NoteFilter { .. }), "min_key" | "max_key") => step(127),
        (N(Note::NoteFilter { .. }), "min_velocity" | "max_velocity") => Domain::Normalized,
        (N(Note::NoteFilter { .. }), "invert") => Domain::Switch,
        (N(Note::VelocityMapper { .. }), "mode") => choices(&[
            VelocityMapMode::Scale,
            VelocityMapMode::Fixed,
            VelocityMapMode::Invert,
        ])?,
        (N(Note::VelocityMapper { .. }), "min" | "max" | "fixed") => Domain::Normalized,
        (N(Note::VelocityMapper { .. }), "curve") => Domain::RelativeDepth,
        (N(Note::NoteLength { .. }), "mode") => choices(&[
            NoteLengthMode::Fixed,
            NoteLengthMode::Scale,
            NoteLengthMode::Clamp,
        ])?,
        (N(Note::NoteLength { .. }), "fixed" | "min" | "max") => Domain::Step {
            minimum: i64::try_from(NoteLengthTicks::MIN).unwrap_or(1),
            maximum: i64::try_from(NoteLengthTicks::MAX).unwrap_or(15_360),
            unit: "ticks",
        },
        (N(Note::NoteLength { .. }), "scale") => Domain::Float {
            minimum: NoteLengthScale::MIN,
            maximum: NoteLengthScale::MAX,
            unit: "x",
            logarithmic: true,
        },
        (N(Note::Arpeggiator(_)), "mode") => choices(&[
            ArpMode::Up,
            ArpMode::Down,
            ArpMode::UpDown,
            ArpMode::DownUp,
            ArpMode::AsPlayed,
            ArpMode::Random,
            ArpMode::Chord,
            ArpMode::Custom,
        ])?,
        (N(Note::Arpeggiator(_)), "velocity") => choices(&[
            ArpVelocity::AsPlayed,
            ArpVelocity::RampUp,
            ArpVelocity::RampDown,
        ])?,
        (N(Note::Arpeggiator(_)), "latch" | "legato" | "continuous_phase") => Domain::Switch,
        (N(Note::Arpeggiator(_)), "octaves") => Domain::Step {
            minimum: i64::from(ArpOctaves::MIN),
            maximum: i64::from(ArpOctaves::MAX),
            unit: "",
        },
        (N(Note::Delay { .. }), "repeats") => step(i64::from(DelayRepeats::MAX)),
        (N(Note::Euclidean { .. }), "pitch") | (M(Mod::MidiCc { .. }), "cc") => step(127),
        (N(Note::Euclidean { .. }), "steps" | "rotation" | "pulses")
        | (N(Note::Ratchet { .. }), "count") => step(u32::MAX.into()),
        (N(Note::Delay { .. }), "delay") => Domain::Step {
            minimum: i64::try_from(DelayTicks::MIN).unwrap_or(0),
            maximum: i64::try_from(DelayTicks::MAX).unwrap_or(i64::MAX),
            unit: "ticks",
        },
        (N(Note::NoteLfo { .. }), "shape") => choices(&[
            LfoShape::Sine,
            LfoShape::Triangle,
            LfoShape::Saw,
            LfoShape::Square,
        ])?,
        (N(Note::Envelope { .. }), "trigger") => {
            choices(&[EnvelopeTrigger::SourceOnset, EnvelopeTrigger::StreamOnset])?
        }
        (M(Mod::Transport { .. }), "source") => choices(&[
            ModTransportSource::BeatPhase,
            ModTransportSource::BarPhase,
            ModTransportSource::Tempo,
            ModTransportSource::PositionBeats,
        ])?,
        (N(Note::Arpeggiator(_)), "gate" | "swing")
        | (N(Note::Humanize { .. }), "velocity" | "gate")
        | (N(Note::ProbabilityGate { .. }), "probability")
        | (N(Note::NoteLfo { .. }), "phase" | "depth")
        | (N(Note::Euclidean { .. }), "velocity")
        | (N(Note::Delay { .. }), "feedback")
        | (N(Note::Ratchet { .. }), "decay")
        | (N(Note::Envelope { .. }), "peak")
        | (M(Mod::Macro { .. }), "value") => Domain::Normalized,
        (M(Mod::Target { .. }), "amount") => Domain::RelativeDepth,
        (N(Note::Chord { .. }), "selection") => Domain::Exact(Exact::ChordSelection),
        (N(Note::Arpeggiator(_)), "rate") => Domain::Exact(Exact::Rate),
        (N(Note::Chord { .. }), "intervals") => Domain::Exact(Exact::Intervals),
        (N(Note::Arpeggiator(_)), "custom") => Domain::Exact(Exact::Offsets),
        (N(Note::StepLfo { .. }), "steps") => Domain::Exact(Exact::Steps),
        (N(Note::Script { .. }), "source") => Domain::Exact(Exact::Source),
        (M(Mod::Macro { .. }), "name") => Domain::Exact(Exact::Name),
        (N(Note::Envelope { .. }), "attack" | "decay")
        | (N(Note::Chord { .. }), "strum")
        | (N(Note::NoteLfo { .. }), "period")
        | (
            N(Note::StepLfo { .. } | Note::Ratchet { .. } | Note::Euclidean { .. }),
            "step_length",
        ) => Domain::Exact(Exact::Ticks),
        (N(Note::Humanize { .. } | Note::ProbabilityGate { .. }), "seed") => {
            Domain::Exact(Exact::Seed)
        }
        (M(Mod::MidiCc { .. }), "channel") => Domain::Exact(Exact::Channel),
        (M(Mod::AudioTap { .. }), "source") | (M(Mod::Target { .. }), "target") => {
            Domain::Exact(Exact::Reference)
        }
        _ => return Err(FieldError::Unknown),
    })
}
