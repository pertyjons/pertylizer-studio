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
definition!(CombFilterDefinition {
    frequency: Frequency,
    key_tracking: UnitValue,
    polarity: Polarity,
    feedback: CombFeedback,
    damping: UnitValue,
    feedforward: UnitValue,
    mix: UnitValue
});
