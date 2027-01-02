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
/// Sound source for `GranularOsc`: either a built-in periodic/noise waveform or a project sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[must_use]
pub enum GranularSource {
    Waveform(GrainSource),
    Sample {
        sample: SampleId,
        #[serde(deserialize_with = "crate::schema::required_option")]
        region: Option<SampleRegion>,
        root_key: MidiNote,
    },
}

/// Sound source for `WavetableOscillator`: either a built-in 5-wave bank or a custom PCM wavetable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[must_use]
pub enum WavetableSource {
    Bank(WavetableSelect),
    Sample {
        sample: SampleId,
        frame_size: WavetableFrameSize,
    },
}

definition!(GranularOscDefinition {
    grain_size: AuthoredMilliseconds,
    density: UnitValue,
    position: UnitValue,
    pos_spread: UnitValue,
    pitch_spread: UnitValue,
    pan_spread: UnitValue,
    freeze: bool,
    window: GrainWindow,
    source: GranularSource,
    level: SignedAmplitude,
    glide_time: GlideTime,
    pitch_tracking: bool,
    direction: PlayDirection,
    scan_rate: GranularScanRate,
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
    source: WavetableSource,
    position: UnitValue,
    warp_mode: WavetableWarp,
    warp_amount: UnitValue,
    detune: AuthoredCents,
    octave: Octaves,
    level: LinearGain,
    glide_time: GlideTime
});
definition!(FmOperatorDefinition {
    ratio: FmOperatorRatio,
    detune: FmOperatorDetune,
    level: UnitValue,
    waveform: FmWaveform,
    attack: AuthoredSeconds,
    decay: AuthoredSeconds,
    sustain: UnitValue,
    release: AuthoredSeconds
});
definition!(FmSynthDefinition {
    algorithm: FmAlgorithm,
    feedback: UnitValue,
    index: FmIndex,
    index_velocity: UnitValue,
    level: UnitValue,
    glide_time: GlideTime,
    ops: [FmOperatorDefinition; 4]
});
