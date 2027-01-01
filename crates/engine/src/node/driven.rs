//! Settings that every source can move, through the prepared record of their node.
//!
//! A kernel reads its settings from the prepared record. The renderer builds that record
//! again for one quantum of one voice while a source moves one of them, so the kernel is the
//! same, moved or not. A setting has a slot only in a plan where something moves or reads it.
//! `driven/table.rs` has one row for each setting. It is generated from the parameter table of
//! the project, where the column `moved_range` puts a setting here.
pub(crate) mod hot;

use super::{ControlRate, ControlSpec, ModulationLaw, NodeKindId, ParameterDefault, ParameterUnit};
use crate::{
    controller::BipolarValue,
    ir::ParameterId,
    node::kernels::ControlIndex,
    quantities::{
        Amplitude, BitDepth, Decibels, FrequencyOffset, Gain, Hertz, MidiNote, Milliseconds,
        NormalizedValue, Octaves, ParameterValue, PitchCents, Ratio, Resonance, Seconds, Semitones,
    },
    voice::{
        EnvelopeTimeScale, SidFrequencyRegister, SidPulseWidthRegister, SidSequenceLength,
        SidSequenceRate, SidWaveformMask, StepCount,
    },
};

/// What a setting is, which decides how a source moves it.
pub(crate) trait Quantity: Copy {
    const DEFAULT: ParameterDefault;
    const LAW: ModulationLaw;

    fn held(value: f32) -> Option<Self>;
    fn parameter(self) -> ParameterValue;
}

macro_rules! quantities {
    ($($quantity:ident: $default:ident($rest:expr), $law:ident;)+) => {$(
        impl Quantity for $quantity {
            const DEFAULT: ParameterDefault = ParameterDefault::$default($rest);
            const LAW: ModulationLaw = ModulationLaw::$law;

            fn held(value: f32) -> Option<Self> {
                Self::new(value).ok()
            }
            fn parameter(self) -> ParameterValue {
                ParameterValue::saturating(self.as_f32())
            }
        }
    )+};
}
quantities! {
    BipolarValue: BipolarValue(Self::CENTER), BipolarAdditive;
    BitDepth: Count(ParameterValue::ZERO), PhysicalLinearAdditive;
    Decibels: Decibels(Self::ZERO), PhysicalLinearAdditive;
    EnvelopeTimeScale: Count(ParameterValue::ZERO), PhysicalLinearAdditive;
    FrequencyOffset: Count(ParameterValue::ZERO), PhysicalLinearAdditive;
    Gain: LinearAmplitude(Amplitude::UNITY), DecibelAdditive;
    Hertz: Hertz(Self::A4), SemitoneAdditive;
    Milliseconds: Milliseconds(Self::ZERO), PhysicalLinearAdditive;
    NormalizedValue: NormalizedValue(Self::FULL), NormalizedAdditive;
    PitchCents: Cents(Self::ZERO), PhysicalLinearAdditive;
    Ratio: Count(ParameterValue::ZERO), PhysicalLinearAdditive;
    Resonance: QualityFactor(Self::BUTTERWORTH), PhysicalLinearAdditive;
    Seconds: Seconds(Self::ZERO), PhysicalLinearAdditive;
    Semitones: Count(ParameterValue::ZERO), PhysicalLinearAdditive;
}

/// Whole numbers, which go to the nearest.
macro_rules! whole_numbers {
    ($($quantity:ident: $raw:ty, $number:ident;)+) => {$(
        impl Quantity for $quantity {
            const DEFAULT: ParameterDefault = ParameterDefault::Count(ParameterValue::ZERO);
            const LAW: ModulationLaw = ModulationLaw::PhysicalLinearAdditive;

            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            fn held(value: f32) -> Option<Self> {
                Self::try_from(value.round() as $raw).ok()
            }
            #[allow(clippy::cast_precision_loss)]
            fn parameter(self) -> ParameterValue {
                ParameterValue::saturating(self.$number() as f32)
            }
        }
    )+};
}
whole_numbers! {
    MidiNote: u8, as_u8;
    Octaves: i32, as_i32;
    SidFrequencyRegister: u32, as_u32;
    SidPulseWidthRegister: u32, as_u32;
    SidSequenceLength: u8, as_u8;
    SidSequenceRate: u8, as_u8;
    SidWaveformMask: u8, as_u8;
    StepCount: u8, as_u8;
}

impl Quantity for bool {
    const DEFAULT: ParameterDefault = ParameterDefault::Gate(ParameterValue::ZERO);
    const LAW: ModulationLaw = ModulationLaw::ThresholdedBoolean;

    fn held(value: f32) -> Option<Self> {
        Some(value >= 0.5)
    }
    fn parameter(self) -> ParameterValue {
        if self {
            ParameterValue::ONE
        } else {
            ParameterValue::ZERO
        }
    }
}

/// Above every parameter that a kind declares by itself.
const FIRST_PARAMETER: u16 = 1 << 15;

const fn control<Q: Quantity>(index: u8, name: &'static str) -> ControlSpec<'static> {
    ControlSpec {
        controller: false,
        control: ControlIndex::driven(index),
        parameter: ParameterId::new(FIRST_PARAMETER + index as u16),
        name,
        default: Q::DEFAULT,
        law: Q::LAW,
        // The record is built once a quantum, from one value of each slot.
        rate: ControlRate::Quantum,
        magnitude: None,
    }
}

/// The controls that a kind has of its own, and then the settings that every source can move.
macro_rules! controls {
    ($kind:ident: $($own:expr),+ $(,)?) => {{
        const OWN: &[ControlSpec<'static>] = &[$($own),+];
        const MOVED: &[ControlSpec<'static>] = driven::hot::controls(NodeKindId::$kind);
        const JOINED: [ControlSpec<'static>; OWN.len() + MOVED.len()] = driven::joined(OWN, MOVED);
        &JOINED
    }};
}
pub(super) use controls;

pub(super) const fn joined<const N: usize>(
    own: &[ControlSpec<'static>],
    moved: &[ControlSpec<'static>],
) -> [ControlSpec<'static>; N] {
    let mut all = [own[0]; N];
    let mut index = 0;
    while index < N {
        all[index] = if index < own.len() {
            own[index]
        } else {
            moved[index - own.len()]
        };
        index += 1;
    }
    all
}

/// The control behind a parameter that [`fields`] named.
pub(crate) fn control_of(parameter: ParameterId) -> Option<ControlIndex> {
    let index = parameter.as_raw().checked_sub(FIRST_PARAMETER)?;
    Some(ControlIndex::driven(u8::try_from(index).ok()?))
}

/// The settings of a module that every source can move: the name, the parameter behind it
/// and what its values are.
pub fn fields(
    kind: NodeKindId,
) -> impl Iterator<Item = (&'static str, ParameterId, ParameterUnit)> {
    (hot::controls(kind).iter())
        .map(|control| (control.name, control.parameter, control.default.unit()))
}

/// The parameter behind one setting of a module.
#[must_use]
pub fn parameter(kind: NodeKindId, name: &str) -> Option<ParameterId> {
    let (_, parameter, _) = fields(kind).find(|(field, ..)| *field == name)?;
    Some(parameter)
}

#[cfg(test)]
mod tests;
