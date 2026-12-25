//! Envelopes, sequencers and modulation sources.
use super::*;

definition!(DriftGeneratorDefinition {
    rate: DriftRate,
    depth: UnitValue,
    smoothness: UnitValue
});
definition!(EuclideanDefinition {
    steps: EuclideanSteps,
    pulses: EuclideanPulses,
    rotation: EuclideanRotation,
    swing: UnitValue,
});
definition!(KineticModulatorDefinition {
    duration: KineticDuration,
    curve: EasingCurve,
    overshoot: UnitValue,
    loop_mode: KineticLoopMode,
    bipolar: bool,
    retrigger: bool,
});
definition!(RandomGatesDefinition {
    density: UnitValue,
    seed: GateSeed,
    burst: UnitValue,
    gate_len: UnitValue,
});
definition!(TuringMachineDefinition {
    mutation: UnitValue,
    range: UnitValue,
    scale: TuringScale,
    length: TuringLength,
});
definition!(EnvelopeDefinition {
    attack: AuthoredSeconds,
    decay: AuthoredSeconds,
    sustain: UnitValue,
    release: AuthoredSeconds,
    time_scale: TimeMultiplier,
    attack_curve: CurveShape,
    decay_curve: CurveShape,
    release_curve: CurveShape,
    velocity_sensitivity: UnitValue
});
definition!(LfoDefinition {
    waveform: LfoWaveform,
    rate: ModulationRate,
    depth: UnitValue,
    phase: PhaseCycle,
    tempo_sync: bool,
    sync_division: AuthoredBeatDivision,
    retrigger: bool
});
