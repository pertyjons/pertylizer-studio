//! Typed creation values. Existing configurations never pass through these defaults.
use super::super::PresetError;
use crate::{
    note_grid::{
        ArpMode, ArpOctaves, ArpRate, ArpVelocity, Arpeggiator, ChordInversion, ChordMode,
        ChordPrefixCount, ChordSelection, ChromaticInterval, DelayRepeats, DelayTicks,
        EnvelopeTrigger, EuclideanPulseCount, EuclideanRotation, EuclideanStepCount, LfoShape,
        NoteGridConfig as Config, NoteLengthMode, NoteLengthScale, NoteLengthTicks, NoteRandomSeed,
        NoteRangePolicy, PitchClass, RatchetCount, ScaleMask, StrumDirection, TransposeSemitones,
        VelocityCurve, VelocityMapMode,
    },
    notes::{NoteVelocity, TickSpan},
    sampling::UnitValue,
    values::ValueError,
};
use perty_core::midi::MidiNote;

/// One new configuration per type in palette order. Resolve each type with
/// [super::module] rather than using palette position as an identity.
pub fn creation_presets() -> Result<[Config; 16], PresetError> {
    Ok([
        Config::ScaleQuantize {
            root: PitchClass::try_from(0).map_err(|_| ValueError::Range)?,
            mask: ScaleMask::try_from(0b1010_1011_0101).map_err(|_| ValueError::Range)?,
        },
        Config::Chord {
            intervals: [0, 4, 7, 0, 0, 0, 0, 0]
                .into_iter()
                .map(ChromaticInterval::new)
                .collect(),
            selection: ChordSelection::Prefix(ChordPrefixCount::new(3)),
            strum: TickSpan::new(0),
            direction: StrumDirection::Up,
            mode: ChordMode::Chromatic,
            root: PitchClass::try_from(0).map_err(|_| ValueError::Range)?,
            mask: ScaleMask::try_from(0b1010_1011_0101).map_err(|_| ValueError::Range)?,
            inversion: ChordInversion::ZERO,
            out_of_range: NoteRangePolicy::Clamp,
        },
        Config::Transpose {
            semitones: TransposeSemitones::ZERO,
            out_of_range: NoteRangePolicy::Clamp,
        },
        Config::NoteFilter {
            min_key: MidiNote::MIN,
            max_key: MidiNote::MAX,
            min_velocity: UnitValue::MIN,
            max_velocity: UnitValue::MAX,
            invert: false,
        },
        Config::VelocityMapper {
            mode: VelocityMapMode::Scale,
            min: UnitValue::MIN,
            max: UnitValue::MAX,
            curve: VelocityCurve::LINEAR,
            fixed: UnitValue::try_from(0.8)?,
        },
        Config::NoteLength {
            mode: NoteLengthMode::Fixed,
            fixed: NoteLengthTicks::try_from(480).map_err(|_| ValueError::Range)?,
            scale: NoteLengthScale::UNITY,
            min: NoteLengthTicks::try_from(60).map_err(|_| ValueError::Range)?,
            max: NoteLengthTicks::try_from(3840).map_err(|_| ValueError::Range)?,
        },
        Config::Arpeggiator(Arpeggiator {
            mode: ArpMode::Up,
            rate: ArpRate::Sixteenth,
            octaves: ArpOctaves::try_from(1).map_err(|_| ValueError::Range)?,
            gate: UnitValue::try_from(0.75)?,
            swing: UnitValue::MIN,
            velocity: ArpVelocity::AsPlayed,
            latch: false,
            legato: false,
            continuous_phase: false,
            custom: Vec::new(),
        }),
        Config::Humanize {
            velocity: UnitValue::try_from(0.15)?,
            gate: UnitValue::MIN,
            seed: NoteRandomSeed::new(0),
        },
        Config::Euclidean {
            steps: EuclideanStepCount::new(16),
            pulses: EuclideanPulseCount::new(4),
            rotation: EuclideanRotation::new(0),
            step_length: TickSpan::new(240),
            pitch: MidiNote::new(60).map_err(|_| ValueError::Range)?,
            velocity: NoteVelocity::new(UnitValue::try_from(80.0 / 127.0)?),
        },
        Config::ProbabilityGate {
            probability: UnitValue::MAX,
            seed: NoteRandomSeed::new(0),
        },
        Config::NoteLfo {
            shape: LfoShape::Sine,
            period: TickSpan::new(960),
            phase: UnitValue::MIN,
            depth: UnitValue::MAX,
        },
        Config::StepLfo {
            steps: vec![
                UnitValue::MAX,
                UnitValue::try_from(0.5)?,
                UnitValue::try_from(0.75)?,
                UnitValue::try_from(0.25)?,
            ],
            step_length: TickSpan::new(240),
        },
        Config::Envelope {
            attack: TickSpan::new(0),
            decay: TickSpan::new(480),
            peak: UnitValue::MAX,
            trigger: EnvelopeTrigger::SourceOnset,
        },
        Config::Script {
            source: "out.pitch = note_pitch".into(),
        },
        Config::Delay {
            delay: DelayTicks::try_from(480).map_err(|_| ValueError::Range)?,
            repeats: DelayRepeats::try_from(3).map_err(|_| ValueError::Range)?,
            feedback: UnitValue::try_from(0.6)?,
        },
        Config::Ratchet {
            step_length: TickSpan::new(120),
            count: RatchetCount::new(4),
            decay: UnitValue::MAX,
        },
    ])
}
