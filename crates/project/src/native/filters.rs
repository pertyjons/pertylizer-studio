//! Filters.
use super::*;

definition!(LadderFilterDefinition {
    cutoff: LadderCutoff,
    resonance: UnitValue,
    drive: SignedAmplitude
});
definition!(FormantFilterDefinition {
    vowel: UnitValue,
    cutoff: FormantCutoff,
    resonance: UnitValue,
    mix: UnitValue
});
definition!(FilterDefinition {
    mode: FilterMode,
    cutoff: Frequency,
    resonance: UnitValue,
    key_tracking: UnitValue,
    drive: LinearGain,
    envelope_amount: BipolarAmount,
    cutoff_mod: BipolarAmount,
    model: FilterModel,
    morph: UnitValue
});
