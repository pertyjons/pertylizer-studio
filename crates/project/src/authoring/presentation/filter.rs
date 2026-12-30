//! Filter creation values.
use crate::native::FilterDefinition;
use perty_core::{
    filter::{FilterMode, FilterModel},
    units::{Gain, Hertz},
};

pub fn creation_preset() -> Result<FilterDefinition, super::PresetError> {
    Ok(FilterDefinition {
        mode: FilterMode::default(),
        model: FilterModel::default(),
        cutoff: Hertz::new(2400.)
            .map_err(|_| crate::values::ValueError::Range)?
            .try_into()?,
        resonance: 0.24.try_into()?,
        key_tracking: 0.0.try_into()?,
        drive: Gain::UNITY.try_into()?,
        envelope_amount: 0.0.try_into()?,
        cutoff_mod: 0.0.try_into()?,
        morph: 0.0.try_into()?,
    })
}
