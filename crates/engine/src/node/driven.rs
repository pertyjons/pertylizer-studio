//! Settings that every source can move, through the prepared record of their node.
//!
//! A kernel reads its settings from the prepared record. The renderer builds that record
//! again for one quantum of one voice while a source moves one of them, so the kernel is the
//! same, moved or not. A setting has a slot only in a plan where something moves or reads it.
//! `driven/table.rs` has one row for each setting. It is generated from the parameter table of
//! the project, where the column `moved_range` puts a setting here.
pub(crate) mod hot;

use super::{
    ControlRate, ControlSpec, ModulationLaw, NodeKindId, ParameterDefault, ParameterUnit, Smoothing,
};
use crate::{
    controller::BipolarValue,
    ir::ParameterId,
    node::kernels::ControlIndex,
    quantities::{
        Decibels, Hertz, Milliseconds, NormalizedValue, ParameterValue, Resonance, SampleRate,
        Seconds,
    },
};

/// What a setting is, which decides how a source moves it.
pub(crate) trait Quantity: Copy {
    const DEFAULT: ParameterDefault;
    const LAW: ModulationLaw;

    fn held(value: f32) -> Option<Self>;
    fn parameter(self) -> ParameterValue;

    /// The highest value at this sample rate.
    fn highest(_rate: SampleRate) -> f32 {
        f32::MAX
    }
}

impl Quantity for Hertz {
    const DEFAULT: ParameterDefault = ParameterDefault::Hertz(Self::A4);
    const LAW: ModulationLaw = ModulationLaw::SemitoneAdditive;

    fn held(value: f32) -> Option<Self> {
        Self::new(value).ok()
    }
    fn parameter(self) -> ParameterValue {
        ParameterValue::from_frequency(self)
    }
    fn highest(rate: SampleRate) -> f32 {
        rate.as_f32() * 0.499
    }
}

impl Quantity for Decibels {
    const DEFAULT: ParameterDefault = ParameterDefault::Decibels(Self::ZERO);
    const LAW: ModulationLaw = ModulationLaw::PhysicalLinearAdditive;

    fn held(value: f32) -> Option<Self> {
        Self::new(value).ok()
    }
    fn parameter(self) -> ParameterValue {
        ParameterValue::from_decibels(self)
    }
}

impl Quantity for Resonance {
    const DEFAULT: ParameterDefault = ParameterDefault::QualityFactor(Self::BUTTERWORTH);
    const LAW: ModulationLaw = ModulationLaw::PhysicalLinearAdditive;

    fn held(value: f32) -> Option<Self> {
        Self::new(value).ok()
    }
    fn parameter(self) -> ParameterValue {
        ParameterValue::from_resonance(self)
    }
}

impl Quantity for NormalizedValue {
    const DEFAULT: ParameterDefault = ParameterDefault::NormalizedValue(Self::FULL);
    const LAW: ModulationLaw = ModulationLaw::NormalizedAdditive;

    fn held(value: f32) -> Option<Self> {
        Self::new(value).ok()
    }
    fn parameter(self) -> ParameterValue {
        ParameterValue::from_level(self)
    }
}

impl Quantity for BipolarValue {
    const DEFAULT: ParameterDefault = ParameterDefault::BipolarValue(Self::CENTER);
    const LAW: ModulationLaw = ModulationLaw::BipolarAdditive;

    fn held(value: f32) -> Option<Self> {
        Self::new(value).ok()
    }
    fn parameter(self) -> ParameterValue {
        ParameterValue::from_bipolar(self)
    }
}

impl Quantity for Milliseconds {
    const DEFAULT: ParameterDefault = ParameterDefault::Milliseconds(Self::ZERO);
    const LAW: ModulationLaw = ModulationLaw::PhysicalLinearAdditive;

    fn held(value: f32) -> Option<Self> {
        Self::new(value).ok()
    }
    fn parameter(self) -> ParameterValue {
        ParameterValue::from_milliseconds(self)
    }
}

impl Quantity for Seconds {
    const DEFAULT: ParameterDefault = ParameterDefault::Seconds(Self::ZERO);
    const LAW: ModulationLaw = ModulationLaw::PhysicalLinearAdditive;

    fn held(value: f32) -> Option<Self> {
        Self::new(value).ok()
    }
    fn parameter(self) -> ParameterValue {
        ParameterValue::from_seconds(self)
    }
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
        smoothing: Smoothing::None,
        rate: ControlRate::Quantum,
        magnitude: None,
    }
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
