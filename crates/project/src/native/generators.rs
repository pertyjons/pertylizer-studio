//! Oscillators, voices and noise.
use super::*;

definition!(SubOscillatorDefinition {
    waveform: SubOscWaveform,
    octave: SubOscOctave,
    level: VoiceLevel,
    glide_time: GlideTime
});
definition!(AdditiveOscDefinition {
    tilt: UnitValue,
    odd_even: UnitValue,
    brightness: UnitValue,
    stretch: UnitValue,
    randomize: UnitValue,
    level: UnitValue,
    glide_time: GlideTime
});
definition!(AmFormantDefinition {
    vowel: UnitValue,
    carrier_ratio: CarrierRatio,
    depth: UnitValue,
    level: UnitValue
});
definition!(MechanicalNoiseDefinition {
    noise_type: MechanicalNoiseType,
    duration: AuthoredMilliseconds,
    cutoff: VoiceFrequency,
    vel_sens: UnitValue,
    level: SignedAmplitude
});
definition!(ChaoticOscDefinition {
    system: ChaoticSystem,
    rate: ChaosRate,
    chaos: UnitValue,
    depth: UnitValue,
});
definition!(FofDefinition {
    vowel: UnitValue,
    formant_shift: UnitValue,
    skirt: UnitValue,
    bandwidth: UnitValue,
    breathiness: UnitValue,
    vibrato_rate: VoiceFrequency,
    vibrato_depth: AuthoredCents,
    unison_voices: ChoirVoices,
    unison_detune: AuthoredCents,
    unison_spread: UnitValue,
    level: UnitValue,
});
definition!(FooglersDefinition {
    tap1: FooglersTap,
    tap2: FooglersTap,
    feedback: FooglersFeedback,
    damping: UnitValue,
    level: UnitValue,
});
definition!(FractalOscDefinition {
    roughness: UnitValue,
    spacing: UnitValue,
    dispersion: UnitValue,
    spread: UnitValue,
    level: UnitValue,
    glide_time: GlideTime,
});
definition!(GranularOscDefinition {
    grain_size: AuthoredMilliseconds,
    density: UnitValue,
    position: UnitValue,
    pos_spread: UnitValue,
    pitch_spread: UnitValue,
    pan_spread: UnitValue,
    freeze: bool,
    window: GrainWindow,
    source: GrainSource,
    level: SignedAmplitude,
    glide_time: GlideTime,
});
definition!(LaSynthDefinition {
    attack_type: LaAttackType,
    attack_time: AttackTransient,
    attack_level: UnitValue,
    x_fade_time: LaCrossfadeTime,
    brightness: UnitValue,
});
definition!(MathOscillatorDefinition {
    algorithm: MathAlgo,
    frequency: LadderCutoff,
    param_a: UnitValue,
    param_b: UnitValue,
    param_c: UnitValue,
    level: SignedAmplitude,
    glide_time: GlideTime,
});
definition!(PadSynthDefinition {
    bandwidth: UnitValue,
    tilt: UnitValue,
    detune: UnitValue,
    base_freq: VoiceFrequency,
    level: UnitValue,
});
definition!(SidOscillatorDefinition {
    noise_seed: SidSeed,
    triangle: bool,
    sawtooth: bool,
    pulse: bool,
    noise: bool,
    freq_reg: SidFrequencyRegister,
    track_pitch: bool,
    pw_reg: SidPulseWidthRegister,
    test: bool,
    ring_mod: bool,
    hard_sync: bool,
    model: SidModel,
    clock: SidClock,
    quality: SidQuality,
    dc_block: bool,
    level: SignedAmplitude,
    glide_time: GlideTime,
    seq_len: SidSequenceLength,
    seq_rate: SidSequenceRate,
    seq_loop: bool,
    waveform_steps: [SidWaveformMask; 16],
    seq_freq_mask: SidFrequencyMask,
    frequency_steps: [SidFrequencyRegister; 16],
});
definition!(VocalTractDefinition {
    tongue: UnitValue,
    constriction: UnitValue,
    lips: UnitValue,
    length: UnitValue,
    nasality: UnitValue,
    breathiness: UnitValue,
    level: UnitValue,
});
definition!(VoiceSynthDefinition {
    vowel: UnitValue,
    formant_shift: UnitValue,
    breathiness: UnitValue,
    open_quotient: UnitValue,
    tilt: UnitValue,
    vibrato_rate: VoiceFrequency,
    vibrato_depth: AuthoredCents,
    unison_voices: ChoirVoices,
    unison_detune: AuthoredCents,
    unison_spread: UnitValue,
    level: UnitValue,
});
definition!(NoiseDefinition {
    noise_type: NoiseType,
    level: LinearGain
});
definition!(WavetableOscillatorDefinition {
    table: WavetableSelect,
    position: UnitValue,
    detune: AuthoredCents,
    octave: Octaves,
    level: LinearGain,
    glide_time: GlideTime
});
