//! Every global insert under test.
use super::*;

pub(super) fn stage_9_11_inserts() -> Vec<(&'static str, IrNodeKind, bool)> {
    vec![
        (
            "Waveshaper",
            IrNodeKind::Waveshaper {
                settings: WaveshaperSettings {
                    curve: WaveshaperCurve::SoftClip,
                    drive: NormalizedValue::new(0.6).unwrap(),
                    bias: BipolarValue::new(0.1).unwrap(),
                    symmetry: BipolarValue::new(-0.1).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            false,
        ),
        (
            "Phaser",
            IrNodeKind::Phaser {
                settings: PhaserSettings {
                    rate: Hertz::new(1.5).unwrap(),
                    depth: NormalizedValue::new(0.8).unwrap(),
                    feedback: BipolarValue::new(0.5).unwrap(),
                    center_freq: Hertz::new(800.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "Univibe",
            IrNodeKind::Univibe {
                settings: UnivibeSettings {
                    rate: Hertz::new(2.0).unwrap(),
                    depth: NormalizedValue::new(0.75).unwrap(),
                    feedback: NormalizedValue::new(0.4).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "Flanger",
            IrNodeKind::Flanger {
                settings: FlangerSettings {
                    rate: Hertz::new(0.8).unwrap(),
                    depth: NormalizedValue::new(0.7).unwrap(),
                    feedback: BipolarValue::new(0.5).unwrap(),
                    delay: Milliseconds::new(4.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "EnsembleChorus",
            IrNodeKind::EnsembleChorus {
                settings: EnsembleChorusSettings {
                    rate: Hertz::new(0.9).unwrap(),
                    depth: Milliseconds::new(2.0).unwrap(),
                    base_delay: Milliseconds::new(8.0).unwrap(),
                    mix: NormalizedValue::FULL,
                    tone: NormalizedValue::new(0.7).unwrap(),
                    noise: NormalizedValue::ZERO,
                    stereo_width: NormalizedValue::FULL,
                    voices: NodeVoiceCount::new(3),
                },
            },
            true,
        ),
        (
            "TransientShaper",
            IrNodeKind::TransientShaper {
                settings: TransientShaperSettings {
                    attack: Decibels::new(6.0).unwrap(),
                    sustain: Decibels::new(-3.0).unwrap(),
                    sensitivity: NormalizedValue::new(0.6).unwrap(),
                    window: Milliseconds::new(10.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "CrossoverSplitter",
            IrNodeKind::CrossoverSplitter {
                settings: CrossoverSplitterSettings {
                    frequency: Hertz::new(600.0).unwrap(),
                    low_gain: NormalizedValue::new(0.8).unwrap(),
                    high_gain: NormalizedValue::new(0.4).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "FrequencyShifter",
            IrNodeKind::FrequencyShifter {
                settings: FrequencyShifterSettings {
                    shift: Hertz::new(45.0).unwrap(),
                    mix: NormalizedValue::FULL,
                    mode: NormalizedValue::new(0.1).unwrap(),
                },
            },
            true,
        ),
        (
            "ModalResonator",
            IrNodeKind::ModalResonator {
                settings: ModalResonatorSettings {
                    base_note: MidiNote::new(60).unwrap(),
                    spread: NormalizedValue::new(0.2).unwrap(),
                    modes: NodeVoiceCount::new(6),
                    decay: NormalizedValue::new(0.9).unwrap(),
                    brightness: NormalizedValue::new(0.6).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "BbdDelay",
            IrNodeKind::BbdDelay {
                settings: BbdDelaySettings {
                    time: Seconds::new(0.012).unwrap(),
                    feedback: NormalizedValue::new(0.6).unwrap(),
                    tone: NormalizedValue::new(0.7).unwrap(),
                    wow_flutter: NormalizedValue::new(0.15).unwrap(),
                    clock_noise: NormalizedValue::ZERO,
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "Reverb",
            IrNodeKind::Reverb {
                settings: ReverbSettings {
                    room_size: NormalizedValue::new(0.8).unwrap(),
                    pre_delay: Seconds::new(0.005).unwrap(),
                    damping: NormalizedValue::new(0.4).unwrap(),
                    width: NormalizedValue::FULL,
                    mix: NormalizedValue::FULL,
                    decay: NormalizedValue::new(0.75).unwrap(),
                    diffusion: NormalizedValue::new(0.7).unwrap(),
                    low_cut: Hertz::new(80.0).unwrap(),
                },
            },
            true,
        ),
        (
            "Chorus",
            IrNodeKind::Chorus {
                settings: ChorusSettings {
                    rate: Hertz::new(1.2).unwrap(),
                    depth: NormalizedValue::new(0.6).unwrap(),
                    mix: NormalizedValue::FULL,
                    voices: NodeVoiceCount::new(3),
                },
            },
            true,
        ),
        (
            "Eq",
            IrNodeKind::Eq {
                settings: EqSettings {
                    low_frequency: Hertz::new(200.0).unwrap(),
                    low_gain: Decibels::new(4.0).unwrap(),
                    mid_frequency: Hertz::new(1_000.0).unwrap(),
                    mid_gain: Decibels::new(-3.0).unwrap(),
                    mid_q: Resonance::new(1.2).unwrap(),
                    high_frequency: Hertz::new(5_000.0).unwrap(),
                    high_gain: Decibels::new(3.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "Limiter",
            IrNodeKind::Limiter {
                settings: LimiterSettings {
                    ceiling: Decibels::new(-6.0).unwrap(),
                    look_ahead: Milliseconds::new(2.0).unwrap(),
                    release: Milliseconds::new(40.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "ReverseGateReverb",
            IrNodeKind::ReverseGateReverb {
                settings: ReverseGateReverbSettings {
                    window: Milliseconds::new(100.0).unwrap(),
                    mode: ReverseGateMode::Reverse,
                    trigger: ReverseGateTrigger::Periodic,
                    threshold: Decibels::new(-24.0).unwrap(),
                    gate_time: Milliseconds::new(20.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "GranularFx",
            IrNodeKind::GranularFx {
                settings: GranularFxSettings {
                    buffer: Seconds::new(0.5).unwrap(),
                    grain_size: Milliseconds::new(15.0).unwrap(),
                    density: NormalizedValue::new(0.6).unwrap(),
                    position: NormalizedValue::new(0.2).unwrap(),
                    pos_spread: NormalizedValue::new(0.1).unwrap(),
                    pitch_spread: NormalizedValue::new(0.1).unwrap(),
                    pan_spread: NormalizedValue::new(0.5).unwrap(),
                    freeze: false,
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "ShimmerReverb",
            IrNodeKind::ShimmerReverb {
                settings: ShimmerReverbSettings {
                    room_size: NormalizedValue::new(0.75).unwrap(),
                    decay: NormalizedValue::new(0.7).unwrap(),
                    damping: NormalizedValue::new(0.4).unwrap(),
                    pre_delay: Seconds::new(0.005).unwrap(),
                    pitch: Semitones::new(12.0).unwrap(),
                    shimmer: NormalizedValue::new(0.5).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "Convolver",
            IrNodeKind::Convolver {
                settings: ConvolverSettings {
                    ir_type: ImpulseResponse::Room,
                    mix: NormalizedValue::FULL,
                    pre_delay: Milliseconds::new(2.0).unwrap(),
                    decay: ConvolverDecay::new(0.2).unwrap(),
                    brightness: NormalizedValue::new(0.7).unwrap(),
                    dynamic: NormalizedValue::ZERO,
                },
            },
            true,
        ),
        (
            "PhaseVocoder",
            IrNodeKind::PhaseVocoder {
                settings: PhaseVocoderSettings {
                    fft_size: FftSizeOption::Fft512,
                    mix: NormalizedValue::FULL,
                    freeze: false,
                    pitch_shift: Semitones::new(5.0).unwrap(),
                },
            },
            true,
        ),
        (
            "SpectralBlur",
            IrNodeKind::SpectralBlur {
                settings: SpectralBlurSettings {
                    fft_size: FftSizeOption::Fft512,
                    mix: NormalizedValue::FULL,
                    freeze: false,
                    blur_time: NormalizedValue::new(0.7).unwrap(),
                    blur_freq: NormalizedValue::new(0.3).unwrap(),
                },
            },
            true,
        ),
        (
            "Vocoder",
            IrNodeKind::Vocoder {
                settings: VocoderSettings {
                    order: NormalizedValue::new(0.5).unwrap(),
                    window_size: Milliseconds::new(10.0).unwrap(),
                    mix: NormalizedValue::FULL,
                },
            },
            true,
        ),
        (
            "MidSide",
            IrNodeKind::MidSide {
                width: NormalizedValue::new(0.75).unwrap(),
                mid_gain: Gain::new(1.0).unwrap(),
                side_gain: Gain::new(1.2).unwrap(),
                rotation: BipolarValue::new(0.2).unwrap(),
                mix: NormalizedValue::FULL,
            },
            false,
        ),
        (
            "TiltEq",
            IrNodeKind::TiltEq {
                tilt: BipolarValue::new(0.5).unwrap(),
                center: CutoffFrequency::new(1_000.0).unwrap(),
                mix: NormalizedValue::FULL,
            },
            true,
        ),
        (
            "HardClipDistortion",
            IrNodeKind::HardClipDistortion {
                drive: NormalizedValue::new(0.6).unwrap(),
                tone: NormalizedValue::new(0.4).unwrap(),
                mix: NormalizedValue::FULL,
            },
            true,
        ),
        (
            "TubeDistortion",
            IrNodeKind::TubeDistortion {
                drive: NormalizedValue::new(0.6).unwrap(),
                tone: NormalizedValue::new(0.4).unwrap(),
                mix: NormalizedValue::FULL,
            },
            true,
        ),
        (
            "FoldbackDistortion",
            IrNodeKind::FoldbackDistortion {
                drive: NormalizedValue::new(0.6).unwrap(),
                tone: NormalizedValue::new(0.4).unwrap(),
                mix: NormalizedValue::FULL,
            },
            true,
        ),
        (
            "BitcrushDistortion",
            IrNodeKind::BitcrushDistortion {
                drive: NormalizedValue::new(0.5).unwrap(),
                tone: NormalizedValue::new(0.4).unwrap(),
                mix: NormalizedValue::FULL,
                bit_depth: BitDepth::new(6.0).unwrap(),
            },
            true,
        ),
        (
            "VariableDistortion",
            IrNodeKind::VariableDistortion {
                drive: NormalizedValue::new(0.6).unwrap(),
                tone: NormalizedValue::new(0.4).unwrap(),
                mix: NormalizedValue::FULL,
            },
            true,
        ),
    ]
}
