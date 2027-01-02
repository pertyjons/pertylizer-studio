//! Effects and audio processors.
use super::*;

definition!(AudioUtilityDefinition {
    gain: AuthoredDecibels,
    invert_left: bool,
    invert_right: bool,
    swap_lr: bool,
    channel_mode: ChannelMode,
    dc_block: bool
});
definition!(ChorusDefinition {
    rate: ModulationRate,
    depth: UnitValue,
    mix: UnitValue,
    voices: ChorusVoiceCount
});
definition!(CompressorDefinition {
    threshold: AuthoredDecibels,
    ratio: CompressionRatio,
    knee: AuthoredDecibels,
    detector: CompressorDetector,
    attack: AuthoredMilliseconds,
    release: AuthoredMilliseconds,
    makeup: AuthoredDecibels,
    mix: UnitValue,
    detector_source: crate::document::DetectorSource,
    sidechain_filter: Frequency
});
definition!(NoiseGateDefinition {
    threshold: AuthoredDecibels,
    range: AuthoredDecibels,
    attack: AuthoredMilliseconds,
    hold: AuthoredMilliseconds,
    release: AuthoredMilliseconds,
    hysteresis: AuthoredDecibels,
    detector_source: crate::document::DetectorSource
});
definition!(DelayDefinition {
    mode: DelayMode,
    time_left: AuthoredSeconds,
    time_right: AuthoredSeconds,
    feedback: UnitValue,
    mix: UnitValue,
    high_cut: DelayHighCut,
    tempo_sync: bool,
    sync_division: AuthoredBeatDivision
});
definition!(WaveshaperDefinition {
    curve: WaveshaperCurve,
    drive: UnitValue,
    bias: BipolarAmount,
    symmetry: BipolarAmount,
    mix: UnitValue
});
definition!(PhaserDefinition {
    rate: SweepRate,
    depth: UnitValue,
    feedback: SweepFeedback,
    center_freq: PhaserCenter,
    mix: UnitValue
});
definition!(UnivibeDefinition {
    rate: VibeRate,
    depth: UnitValue,
    feedback: VibeFeedback,
    mix: UnitValue
});
definition!(FlangerDefinition {
    rate: SweepRate,
    depth: UnitValue,
    feedback: SweepFeedback,
    delay: FlangerDelay,
    mix: UnitValue
});
definition!(EnsembleChorusDefinition {
    rate: EnsembleRate,
    depth: EnsembleDepth,
    base_delay: EnsembleDelay,
    mix: UnitValue,
    tone: UnitValue,
    noise: UnitValue,
    stereo_width: UnitValue,
    voices: EnsembleVoices
});
definition!(TransientShaperDefinition {
    attack: TransientGain,
    sustain: TransientGain,
    sensitivity: UnitValue,
    window: TransientWindow,
    mix: UnitValue
});
definition!(CrossoverSplitterDefinition {
    frequency: CrossoverFrequency,
    low_gain: UnitValue,
    high_gain: UnitValue,
    mix: UnitValue
});
definition!(FrequencyShifterDefinition {
    shift: ShiftFrequency,
    mix: UnitValue,
    mode: FrequencyShifterMode
});
definition!(ModalResonatorDefinition {
    base_note: ModalNote,
    spread: UnitValue,
    modes: ModalModes,
    decay: UnitValue,
    brightness: UnitValue,
    mix: UnitValue
});
definition!(BbdDelayDefinition {
    time: BbdTime,
    feedback: VibeFeedback,
    tone: UnitValue,
    wow_flutter: UnitValue,
    clock_noise: UnitValue,
    mix: UnitValue
});
definition!(ReverseGateReverbDefinition {
    window: ReverseWindow,
    mode: ReverseGateMode,
    trigger: ReverseGateTrigger,
    threshold: ReverseThreshold,
    gate_time: GateTime,
    mix: UnitValue
});
definition!(GranularFxDefinition {
    buffer: GrainBufferTime,
    grain_size: GrainSize,
    density: UnitValue,
    position: UnitValue,
    pos_spread: UnitValue,
    pitch_spread: UnitValue,
    pan_spread: UnitValue,
    freeze: bool,
    mix: UnitValue
});
definition!(ShimmerReverbDefinition {
    room_size: UnitValue,
    decay: UnitValue,
    damping: UnitValue,
    pre_delay: ShimmerPreDelay,
    pitch: ShimmerPitch,
    shimmer: UnitValue,
    mix: UnitValue
});
definition!(VocoderDefinition {
    order: VocoderOrder,
    window_size: VocoderWindow,
    mix: UnitValue,
    detector_source: crate::document::DetectorSource
});
definition!(RingModDefinition {
    carrier_freq: RingFrequency,
    carrier_wave: Waveform,
    mix: UnitValue,
    freq_ratio: CarrierRatio,
    key_track: UnitValue
});
definition!(BodyResonanceDefinition {
    freq: VoiceFrequency,
    resonance: UnitValue,
    size: UnitValue,
    bright: UnitValue,
    mix: UnitValue
});
/// Impulse-response source for `Convolver`: either a built-in generated IR or a project WAV sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[must_use]
pub enum IrSource {
    Generated(ImpulseResponse),
    Sample {
        sample: SampleId,
        #[serde(deserialize_with = "crate::schema::required_option")]
        region: Option<SampleRegion>,
        normalize: bool,
    },
}

definition!(ConvolverDefinition {
    source: IrSource,
    mix: UnitValue,
    pre_delay: AuthoredMilliseconds,
    decay: ConvolverDecay,
    brightness: UnitValue,
    dynamic: UnitValue,
});
definition!(PhaseVocoderDefinition {
    pitch_shift: AuthoredSemitones,
    freeze: bool,
    fft_size: FftSizeOption,
    mix: UnitValue,
});
definition!(SpectralBlurDefinition {
    fft_size: FftSizeOption,
    blur_time: UnitValue,
    blur_freq: UnitValue,
    freeze: bool,
    mix: UnitValue,
});
definition!(TiltEqDefinition {
    tilt: BipolarAmount,
    center_freq: TiltCenterFrequency,
    mix: UnitValue
});
definition!(DistortionDefinition {
    mode: DistortionMode,
    drive: UnitValue,
    tone: UnitValue,
    mix: UnitValue,
    bit_depth: ContinuousBitDepth
});
definition!(EqBandDefinition {
    enabled: bool,
    shape: EqShape,
    frequency: Frequency,
    gain: AuthoredDecibels,
    q: QualityFactor
});
definition!(EqDefinition {
    bands: [EqBandDefinition; 6],
    output_trim: AuthoredDecibels
});
definition!(LimiterDefinition {
    ceiling: AuthoredDecibels,
    look_ahead: AuthoredMilliseconds,
    release: AuthoredMilliseconds,
    mix: UnitValue
});
definition!(ReverbDefinition {
    room_size: UnitValue,
    pre_delay: AuthoredSeconds,
    damping: UnitValue,
    width: UnitValue,
    mix: UnitValue,
    decay: UnitValue,
    diffusion: UnitValue,
    low_cut: Frequency
});
