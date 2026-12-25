//! Filter creation values.
use crate::choices::{FilterMode, FilterModel};
use crate::native::FilterDefinition;

pub fn creation_preset() -> Result<FilterDefinition, super::PresetError> {
    Ok(FilterDefinition {
        mode: FilterMode::default(),
        model: FilterModel::default(),
        cutoff: perty_core::Hertz::new(2400.)
            .map_err(|_| crate::values::ValueError::Range)?
            .try_into()?,
        resonance: 0.24.try_into()?,
        key_tracking: 0.0.try_into()?,
        drive: perty_core::Gain::UNITY.try_into()?,
        envelope_amount: 0.0.try_into()?,
        cutoff_mod: 0.0.try_into()?,
        morph: 0.0.try_into()?,
    })
}
