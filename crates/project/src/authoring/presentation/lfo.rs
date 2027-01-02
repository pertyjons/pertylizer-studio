//! LFO creation values.
use crate::native::{GateSeed, LfoDefinition};
use perty_core::{modulation::LfoWaveform, units::Hertz};

pub fn creation_preset() -> Result<LfoDefinition, super::PresetError> {
    Ok(LfoDefinition {
        waveform: LfoWaveform::Sine,
        rate: Hertz::new(1.0)
            .map_err(|_| crate::values::ValueError::Range)?
            .try_into()?,
        depth: 1.0.try_into()?,
        phase: 0.0.try_into()?,
        tempo_sync: false,
        sync_division: 1.0_f32.try_into()?,
        retrigger: false,
        seed: GateSeed::new(42),
    })
}
