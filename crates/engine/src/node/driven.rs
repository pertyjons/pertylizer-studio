//! Settings that every source can move, through the prepared record of their node.
//!
//! A kernel reads its settings from the prepared record. The renderer builds that record
//! again for one quantum of one voice while a source moves one of them, so the kernel is the
//! same, moved or not. The table in `driven/hot.rs` has one row for each setting.
pub(crate) mod hot;

use super::{
    ControlRate, ControlSpec, ModulationLaw, NodeKindId, ParameterDefault, ParameterUnit, Smoothing,
};
use crate::{
    ir::ParameterId,
    node::kernels::ControlIndex,
    quantities::{Decibels, Hertz, NormalizedValue, ParameterValue, Resonance, SampleRate},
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

const fn control<Q: Quantity>(index: u8, name: &'static str) -> ControlSpec<'static> {
    ControlSpec {
        controller: false,
        control: ControlIndex::new(index),
        parameter: ParameterId::new(index as u16),
        name,
        default: Q::DEFAULT,
        law: Q::LAW,
        // The record is built once a quantum, so a ramp inside one is never read.
        smoothing: Smoothing::None,
        rate: ControlRate::Quantum,
        magnitude: None,
    }
}

/// The parameter behind a setting of a module, and what its values are.
#[must_use]
pub fn field(kind: NodeKindId, name: &str) -> Option<(ParameterId, ParameterUnit)> {
    let mut controls = hot::controls(kind).iter();
    let control = controls.find(|control| control.name == name)?;
    Some((control.parameter, control.default.unit()))
}

#[cfg(test)]
mod tests;
