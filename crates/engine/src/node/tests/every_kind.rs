//! One declaration of every node kind.
use super::*;

pub(crate) fn every_kind() -> Vec<IrNodeKind> {
    vec![
        IrNodeKind::Script {
            program: crate::script::ScriptRef::new(0),
        },
        IrNodeKind::AudioScript {
            program: crate::script::ScriptRef::new(0),
        },
        IrNodeKind::Controller {
            kind: crate::controller::ControllerKind::ModWheel,
        },
        IrNodeKind::Controller {
            kind: crate::controller::ControllerKind::Aftertouch,
        },
        IrNodeKind::Controller {
            kind: crate::controller::ControllerKind::PitchBend,
        },
        IrNodeKind::Controller {
            kind: crate::controller::ControllerKind::MidiCc(
                crate::controller::MidiCcNumber::new(2).expect("CC"),
            ),
        },
        IrNodeKind::NoteSource {
            kind: crate::controller::NoteSource::Velocity,
        },
        IrNodeKind::NoteSource {
            kind: crate::controller::NoteSource::NoteNumber,
        },
        IrNodeKind::NoteSource {
            kind: crate::controller::NoteSource::Pressure,
        },
        IrNodeKind::NoteSource {
            kind: crate::controller::NoteSource::ReleaseVelocity,
        },
        IrNodeKind::NoteSource {
            kind: crate::controller::NoteSource::Gate,
        },
        IrNodeKind::NoteSource {
            kind: crate::controller::NoteSource::Frequency,
        },
        IrNodeKind::Silence,
        IrNodeKind::Constant {
            level: Amplitude::UNITY,
        },
        IrNodeKind::ControlConstant {
            value: NormalizedValue::FULL,
        },
        IrNodeKind::ModulationAmount {
            settings: crate::voice::ModulationAmountSettings {
                amount: crate::controller::BipolarValue::MAX,
            },
        },
        IrNodeKind::TransportClock {
            source: crate::ir::TransportClockSource::BeatPhase,
            tempo: crate::tempo::Bpm::DEFAULT,
        },
        IrNodeKind::Impulse {
            position: PlanPosition::ZERO,
        },
        IrNodeKind::Sine {
            frequency: crate::quantities::Hertz::ZERO,
            amplitude: Amplitude::UNITY,
        },
        IrNodeKind::Saw {
            frequency: crate::quantities::Hertz::ZERO,
            amplitude: Amplitude::UNITY,
        },
        IrNodeKind::Gain {
            factor: Gain::UNITY,
        },
        IrNodeKind::Sampler {
            pitch_tracking: crate::sample::PitchTracking::Follow,
            fine_tune: crate::quantities::Cents::ZERO,
            map: crate::sample::SampleMapRef::new(0),
            level: crate::quantities::Gain::UNITY,
            velocity_sensitivity: NormalizedValue::FULL,
            start_offset: NormalizedValue::ZERO,
            play_mode: crate::sample::SamplerPlayMode::Sustain,
            direction: crate::sample::PlayDirection::Forward,
        },
        IrNodeKind::NoteSampler {
            pitch_tracking: crate::sample::PitchTracking::Follow,
            fine_tune: crate::quantities::Cents::ZERO,
            map: crate::sample::SampleMapRef::new(0),
            level: crate::quantities::Gain::UNITY,
            velocity_sensitivity: NormalizedValue::FULL,
            start_offset: NormalizedValue::ZERO,
            play_mode: crate::sample::SamplerPlayMode::Sustain,
            direction: crate::sample::PlayDirection::Forward,
        },
        IrNodeKind::VelocityScaler {
            sensitivity: crate::quantities::NormalizedValue::FULL,
        },
        IrNodeKind::Channel {
            fader: Amplitude::UNITY,
            pan: crate::controller::BipolarValue::ZERO,
            muted: false,
        },
        IrNodeKind::Mix,
        IrNodeKind::MonoSum,
        IrNodeKind::ControlSum,
        IrNodeKind::Balance {
            level: Amplitude::UNITY,
            pan: crate::controller::BipolarValue::ZERO,
            muted: false,
        },
        IrNodeKind::Trim {
            level: Amplitude::UNITY,
        },
        IrNodeKind::MasterGain {
            level: Amplitude::UNITY,
        },
        IrNodeKind::Send {
            level: Amplitude::UNITY,
            muted: false,
        },
        IrNodeKind::PostFaderSend {
            fader: Amplitude::UNITY,
            pan: crate::controller::BipolarValue::ZERO,
            muted: false,
            level: Amplitude::UNITY,
        },
        IrNodeKind::SoftClip,
        IrNodeKind::HardClamp,
        IrNodeKind::Waveshaper {
            settings: crate::inserts::WaveshaperSettings {
                curve: crate::inserts::WaveshaperCurve::SineFold,
                drive: crate::quantities::NormalizedValue::new(0.65).unwrap(),
                bias: crate::controller::BipolarValue::new(-0.1).unwrap(),
                symmetry: crate::controller::BipolarValue::new(0.3).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.7).unwrap(),
            },
        },
        IrNodeKind::Phaser {
            settings: crate::inserts::PhaserSettings {
                rate: crate::quantities::Hertz::new(0.45).unwrap(),
                depth: crate::quantities::NormalizedValue::new(0.8).unwrap(),
                feedback: crate::controller::BipolarValue::new(-0.4).unwrap(),
                center_freq: crate::quantities::Hertz::new(1234.5).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.65).unwrap(),
            },
        },
        IrNodeKind::Univibe {
            settings: crate::inserts::UnivibeSettings {
                rate: crate::quantities::Hertz::new(1.2).unwrap(),
                depth: crate::quantities::NormalizedValue::new(0.85).unwrap(),
                feedback: crate::quantities::NormalizedValue::new(0.6).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.75).unwrap(),
            },
        },
        IrNodeKind::Flanger {
            settings: crate::inserts::FlangerSettings {
                rate: crate::quantities::Hertz::new(1.1).unwrap(),
                depth: crate::quantities::NormalizedValue::new(0.8).unwrap(),
                feedback: crate::controller::BipolarValue::new(-0.55).unwrap(),
                delay: crate::quantities::Milliseconds::new(2.3).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.7).unwrap(),
            },
        },
        IrNodeKind::EnsembleChorus {
            settings: crate::inserts::EnsembleChorusSettings {
                rate: crate::quantities::Hertz::new(0.65).unwrap(),
                depth: crate::quantities::Milliseconds::new(1.7).unwrap(),
                base_delay: crate::quantities::Milliseconds::new(15.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                tone: crate::quantities::NormalizedValue::new(0.67).unwrap(),
                noise: crate::quantities::NormalizedValue::new(0.2).unwrap(),
                stereo_width: crate::quantities::NormalizedValue::new(0.75).unwrap(),
                voices: crate::inserts::NodeVoiceCount::DUAL,
            },
        },
        IrNodeKind::TransientShaper {
            settings: crate::inserts::TransientShaperSettings {
                attack: crate::quantities::Decibels::new(0.0).unwrap(),
                sustain: crate::quantities::Decibels::new(0.0).unwrap(),
                sensitivity: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                window: crate::quantities::Milliseconds::new(10.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::CrossoverSplitter {
            settings: crate::inserts::CrossoverSplitterSettings {
                frequency: crate::quantities::Hertz::new(1000.0).unwrap(),
                low_gain: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                high_gain: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::FrequencyShifter {
            settings: crate::inserts::FrequencyShifterSettings {
                shift: crate::quantities::FrequencyOffset::new(0.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                mode: crate::inserts::FrequencyShifterMode::Up,
            },
        },
        IrNodeKind::ModalResonator {
            settings: crate::inserts::ModalResonatorSettings {
                base_note: crate::quantities::MidiNote::new(60).unwrap(),
                spread: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                modes: crate::inserts::NodeVoiceCount::new(8),
                decay: crate::quantities::NormalizedValue::new(0.6).unwrap(),
                brightness: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::BbdDelay {
            settings: crate::inserts::BbdDelaySettings {
                time: crate::quantities::Seconds::new(0.3).unwrap(),
                feedback: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                tone: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                wow_flutter: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                clock_noise: crate::quantities::NormalizedValue::new(0.2).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.5).unwrap(),
            },
        },
        IrNodeKind::Reverb {
            settings: crate::inserts::ReverbSettings {
                room_size: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                pre_delay: crate::quantities::Seconds::new(0.0).unwrap(),
                damping: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                width: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                decay: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                diffusion: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                low_cut: crate::quantities::Hertz::new(80.0).unwrap(),
            },
        },
        IrNodeKind::Chorus {
            settings: crate::inserts::ChorusSettings {
                rate: crate::quantities::Hertz::new(0.5).unwrap(),
                depth: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                voices: crate::inserts::NodeVoiceCount::new(2),
            },
        },
        IrNodeKind::Eq {
            settings: crate::inserts::EqSettings::default(),
        },
        IrNodeKind::Limiter {
            settings: crate::inserts::LimiterSettings {
                ceiling: crate::quantities::Decibels::new(-0.3).unwrap(),
                look_ahead: crate::quantities::Milliseconds::new(3.0).unwrap(),
                release: crate::quantities::Milliseconds::new(100.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::ReverseGateReverb {
            settings: crate::inserts::ReverseGateReverbSettings {
                window: crate::quantities::Milliseconds::new(600.0).unwrap(),
                mode: crate::inserts::ReverseGateMode::Reverse,
                trigger: crate::inserts::ReverseGateTrigger::Periodic,
                threshold: crate::quantities::Decibels::new(-24.0).unwrap(),
                gate_time: crate::quantities::Milliseconds::new(120.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::GranularFx {
            settings: crate::inserts::GranularFxSettings {
                buffer: crate::quantities::Seconds::new(2.0).unwrap(),
                grain_size: crate::quantities::Milliseconds::new(40.0).unwrap(),
                density: crate::quantities::NormalizedValue::new(0.6).unwrap(),
                position: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                pos_spread: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                pitch_spread: crate::quantities::NormalizedValue::new(0.2).unwrap(),
                pan_spread: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                freeze: false,
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::ShimmerReverb {
            settings: crate::inserts::ShimmerReverbSettings {
                room_size: crate::quantities::NormalizedValue::new(0.6).unwrap(),
                decay: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                damping: crate::quantities::NormalizedValue::new(0.4).unwrap(),
                pre_delay: crate::quantities::Seconds::new(0.0).unwrap(),
                pitch: crate::quantities::Semitones::new(12.0).unwrap(),
                shimmer: crate::quantities::NormalizedValue::new(0.35).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.4).unwrap(),
            },
        },
        IrNodeKind::Convolver {
            settings: crate::inserts::ConvolverSettings {
                source: crate::inserts::ConvolverSource::Generated(
                    crate::inserts::ImpulseResponse::Plate,
                ),
                mix: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                pre_delay: crate::quantities::Milliseconds::new(0.0).unwrap(),
                decay: crate::inserts::ConvolverDecay::FULL,
                brightness: crate::quantities::NormalizedValue::new(0.8).unwrap(),
                dynamic: crate::quantities::NormalizedValue::new(0.0).unwrap(),
            },
        },
        IrNodeKind::PhaseVocoder {
            settings: crate::inserts::PhaseVocoderSettings {
                fft_size: crate::inserts::FftSizeOption::Fft1024,
                mix: crate::quantities::NormalizedValue::MAX,
                freeze: false,
                pitch_shift: crate::quantities::Semitones::new(0.0).unwrap(),
            },
        },
        IrNodeKind::SpectralBlur {
            settings: crate::inserts::SpectralBlurSettings {
                fft_size: crate::inserts::FftSizeOption::Fft1024,
                mix: crate::quantities::NormalizedValue::MAX,
                freeze: false,
                blur_time: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                blur_freq: crate::quantities::NormalizedValue::new(0.3).unwrap(),
            },
        },
        IrNodeKind::Vocoder {
            settings: crate::inserts::VocoderSettings {
                order: crate::voice::StepCount::new(18),
                window_size: crate::quantities::Milliseconds::new(20.0).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                sidechain_enabled: false,
            },
        },
        IrNodeKind::BodyResonance {
            settings: crate::voice::BodyResonanceSettings {
                freq: crate::quantities::Hertz::new(200.0).unwrap(),
                resonance: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                size: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                bright: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                mix: crate::quantities::NormalizedValue::new(0.3).unwrap(),
            },
        },
        IrNodeKind::VectorMixer {
            settings: crate::voice::VectorMixerSettings {
                x: crate::controller::BipolarValue::CENTER,
                y: crate::controller::BipolarValue::CENTER,
            },
        },
        IrNodeKind::LadderFilter {
            settings: crate::voice::LadderFilterSettings {
                cutoff: crate::quantities::Hertz::new(1000.0).unwrap(),
                resonance: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                drive: crate::quantities::Gain::new(1.0).unwrap(),
            },
        },
        IrNodeKind::FormantFilter {
            settings: crate::voice::FormantFilterSettings {
                vowel: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                cutoff: crate::quantities::Hertz::new(1000.0).unwrap(),
                resonance: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                mix: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::DriftGenerator {
            settings: crate::voice::DriftGeneratorSettings {
                seed: crate::voice::VoiceNoiseSeed::from_identity(1),
                rate: crate::quantities::Hertz::new(0.2).unwrap(),
                depth: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                smoothness: crate::quantities::NormalizedValue::new(0.7).unwrap(),
            },
        },
        IrNodeKind::SubOscillator {
            settings: crate::voice::SubOscillatorSettings {
                waveform: crate::voice::SubOscWaveform::Square,
                octave: crate::voice::SubOscOctave::MinusOne,
                level: crate::quantities::Gain::new(0.5).unwrap(),
                glide_time: crate::quantities::Seconds::new(0.0).unwrap(),
            },
        },
        IrNodeKind::AdditiveOsc {
            settings: crate::voice::AdditiveOscSettings {
                tilt: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                odd_even: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                brightness: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                stretch: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                randomize: crate::quantities::NormalizedValue::new(0.1).unwrap(),
                level: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                glide_time: crate::quantities::Seconds::new(0.0).unwrap(),
            },
        },
        IrNodeKind::AmFormant {
            settings: crate::voice::AmFormantSettings {
                vowel: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                carrier_ratio: crate::quantities::Ratio::new(1.0).unwrap(),
                depth: crate::quantities::NormalizedValue::new(0.8).unwrap(),
                level: crate::quantities::NormalizedValue::new(0.8).unwrap(),
            },
        },
        IrNodeKind::RingMod {
            settings: crate::voice::RingModSettings {
                carrier_freq: crate::quantities::Hertz::new(440.0).unwrap(),
                carrier_wave: crate::voice::Waveform::Sine,
                mix: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                freq_ratio: crate::quantities::Ratio::new(1.0).unwrap(),
                key_track: crate::quantities::NormalizedValue::new(0.0).unwrap(),
            },
        },
        IrNodeKind::Noise {
            settings: crate::voice::NoiseSettings {
                color: crate::voice::NoiseType::Pink,
                seed: crate::voice::VoiceNoiseSeed::new(1),
                level: crate::quantities::Gain::new(1.0).unwrap(),
            },
        },
        IrNodeKind::Mixer {
            settings: crate::voice::MixerSettings {
                input_levels: [crate::quantities::Gain::new(1.0).unwrap(); 8],
                master: crate::quantities::Gain::new(1.0).unwrap(),
                mute: false,
                limiter_enabled: false,
            },
        },
        IrNodeKind::ControlMixer {
            settings: crate::voice::MixerSettings {
                input_levels: [crate::quantities::Gain::new(1.0).unwrap(); 8],
                master: crate::quantities::Gain::new(1.0).unwrap(),
                mute: false,
                limiter_enabled: false,
            },
        },
        IrNodeKind::AudioInput {
            settings: crate::voice::AudioInputSettings {
                level: crate::quantities::Gain::UNITY,
            },
        },
        IrNodeKind::Wavetable {
            settings: crate::voice::WavetableSettings {
                source: crate::voice::WavetableSource::Bank(crate::voice::WavetableSelect::Basic),
                position: crate::quantities::NormalizedValue::ZERO,
                warp_mode: crate::voice::WavetableWarp::None,
                warp_amount: crate::quantities::NormalizedValue::ZERO,
                detune: crate::quantities::PitchCents::new(0.0).unwrap(),
                octave: crate::quantities::Octaves::ZERO,
                level: crate::quantities::Gain::new(1.0).unwrap(),
                glide_time: crate::quantities::Seconds::new(0.0).unwrap(),
            },
        },
        IrNodeKind::Mseg {
            settings: crate::voice::MsegSettings {
                segments: [crate::voice::MsegSegment {
                    time: crate::quantities::Seconds::new(0.01).unwrap(),
                    level: crate::quantities::NormalizedValue::MAX,
                    curve: crate::controller::BipolarValue::ZERO,
                }; 16],
                active: crate::voice::StepCount::new(4),
                sustain: crate::voice::MsegSlot::new(2).unwrap(),
                loop_start: crate::voice::MsegSlot::new(0).unwrap(),
                loop_end: crate::voice::MsegSlot::new(1).unwrap(),
                loop_enabled: false,
                time_scale: crate::voice::EnvelopeTimeScale::UNITY,
            },
        },
        IrNodeKind::MechanicalNoise {
            settings: crate::voice::MechanicalNoiseSettings {
                seed: crate::voice::VoiceNoiseSeed::from_identity(1),
                noise_type: crate::voice::MechanicalNoiseType::KeyDown,
                duration: crate::quantities::Milliseconds::new(10.0).unwrap(),
                cutoff: crate::quantities::Hertz::new(3000.0).unwrap(),
                vel_sens: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                level: crate::quantities::Gain::new(0.1).unwrap(),
            },
        },
        IrNodeKind::KineticModulator {
            settings: crate::voice::KineticModulatorSettings {
                duration: crate::quantities::Seconds::new(0.5).unwrap(),
                curve: crate::voice::EasingCurve::CubicOut,
                overshoot: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                loop_mode: crate::voice::KineticLoopMode::OneShot,
                bipolar: false,
                retrigger: true,
            },
        },
        IrNodeKind::Fooglers {
            settings: crate::voice::FooglersSettings {
                tap1: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                tap2: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                feedback: crate::quantities::NormalizedValue::new(0.8).unwrap(),
                damping: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                level: crate::quantities::NormalizedValue::new(0.5).unwrap(),
            },
        },
        IrNodeKind::LaSynth {
            settings: crate::voice::LaSynthSettings {
                attack_type: crate::voice::LaAttackType::Click,
                attack_time: crate::quantities::Milliseconds::new(30.0).unwrap(),
                attack_level: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                x_fade_time: crate::quantities::Milliseconds::new(50.0).unwrap(),
                brightness: crate::quantities::NormalizedValue::new(0.5).unwrap(),
            },
        },
        IrNodeKind::PadSynth {
            settings: crate::voice::PadSynthSettings {
                bandwidth: crate::quantities::NormalizedValue::new(0.4).unwrap(),
                tilt: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                detune: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                base_freq: crate::quantities::Hertz::new(261.63).unwrap(),
                level: crate::quantities::NormalizedValue::new(0.8).unwrap(),
            },
        },
        IrNodeKind::ChaoticOsc {
            settings: crate::voice::ChaoticOscSettings {
                system: crate::voice::ChaoticSystem::Rossler,
                rate: crate::quantities::Hertz::new(1.0).unwrap(),
                chaos: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                depth: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::MathOscillator {
            settings: crate::voice::MathOscillatorSettings {
                algorithm: crate::voice::MathAlgo::SineFM,
                frequency: crate::quantities::Hertz::new(440.0).unwrap(),
                param_a: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                param_b: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                param_c: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                level: crate::quantities::Gain::new(1.0).unwrap(),
                glide_time: crate::quantities::Seconds::new(0.0).unwrap(),
            },
        },
        IrNodeKind::BeatDetector {
            settings: crate::voice::BeatDetectorSettings {
                sensitivity: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                filter_freq: crate::quantities::Hertz::new(150.0).unwrap(),
                hold_time: crate::quantities::Milliseconds::new(50.0).unwrap(),
            },
        },
        IrNodeKind::PitchTracker {
            settings: crate::voice::PitchTrackerSettings {
                sensitivity: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                min_freq: crate::quantities::Hertz::new(50.0).unwrap(),
                max_freq: crate::quantities::Hertz::new(2000.0).unwrap(),
                smoothing: crate::quantities::NormalizedValue::new(0.3).unwrap(),
            },
        },
        IrNodeKind::KeyboardPanner {
            settings: crate::voice::KeyboardPannerSettings {
                spread: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                center: crate::quantities::MidiNote::new(60).unwrap(),
                curve: crate::controller::BipolarValue::new(0.0).unwrap(),
                invert: crate::voice::Polarity::Normal,
            },
        },
        IrNodeKind::FractalOsc {
            settings: crate::voice::FractalOscSettings {
                roughness: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                spacing: crate::quantities::NormalizedValue::new(0.11).unwrap(),
                dispersion: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                spread: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                level: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                glide_time: crate::quantities::Seconds::new(0.0).unwrap(),
            },
        },
        IrNodeKind::Euclidean {
            settings: crate::voice::EuclideanSettings {
                tempo: crate::tempo::Bpm::DEFAULT,
                steps: crate::voice::StepCount::new(16),
                pulses: crate::voice::StepCount::new(4),
                rotation: crate::voice::StepCount::new(0),
                swing: crate::quantities::NormalizedValue::new(0.0).unwrap(),
            },
        },
        IrNodeKind::RandomGates {
            settings: crate::voice::RandomGatesSettings {
                tempo: crate::tempo::Bpm::DEFAULT,
                density: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                seed: crate::voice::VoiceNoiseSeed::new(42),
                burst: crate::quantities::NormalizedValue::new(0.1).unwrap(),
                gate_len: crate::quantities::NormalizedValue::new(0.5).unwrap(),
            },
        },
        IrNodeKind::TuringMachine {
            settings: crate::voice::TuringMachineSettings {
                tempo: crate::tempo::Bpm::DEFAULT,
                mutation: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                range: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                scale: crate::voice::TuringScale::Chromatic,
                length: crate::voice::StepCount::new(16),
            },
        },
        IrNodeKind::GranularOsc {
            settings: crate::voice::GranularOscSettings {
                grain_size: crate::quantities::Milliseconds::new(50.0).unwrap(),
                density: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                position: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                pos_spread: crate::quantities::NormalizedValue::new(0.1).unwrap(),
                pitch_spread: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                pan_spread: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                freeze: false,
                window: crate::voice::GrainWindow::Hann,
                source: crate::voice::GrainSourceKind::Waveform(crate::voice::GrainSource::Saw),
                level: crate::quantities::Gain::new(1.0).unwrap(),
                glide_time: crate::quantities::Seconds::new(0.0).unwrap(),
                pitch_tracking: true,
                direction: crate::voice::PlayDirection::Forward,
                scan_rate: crate::quantities::Gain::UNITY,
            },
        },
        IrNodeKind::VocalTract {
            settings: crate::voice::VocalTractSettings {
                tongue: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                constriction: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                lips: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                length: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                nasality: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                breathiness: crate::quantities::NormalizedValue::new(0.1).unwrap(),
                level: crate::quantities::NormalizedValue::new(0.8).unwrap(),
            },
        },
        IrNodeKind::SpatialPanner {
            settings: crate::voice::SpatialPannerSettings {
                x: crate::controller::BipolarValue::new(0.0).unwrap(),
                y: crate::controller::BipolarValue::new(0.4).unwrap(),
                z: crate::controller::BipolarValue::new(0.0).unwrap(),
                diffusion: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                er_level: crate::quantities::NormalizedValue::new(0.4).unwrap(),
                direct_level: crate::quantities::NormalizedValue::new(1.0).unwrap(),
                absorption: crate::quantities::NormalizedValue::new(0.4).unwrap(),
                air_absorption: crate::quantities::NormalizedValue::new(0.1).unwrap(),
                distance: crate::quantities::NormalizedValue::new(1.0).unwrap(),
            },
        },
        IrNodeKind::Fof {
            settings: crate::voice::FofSettings {
                vowel: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                formant_shift: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                skirt: crate::quantities::NormalizedValue::new(0.3).unwrap(),
                bandwidth: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                breathiness: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                vibrato_rate: crate::quantities::Hertz::new(5.5).unwrap(),
                vibrato_depth: crate::quantities::PitchCents::new(0.0).unwrap(),
                unison_voices: crate::voice::StepCount::new(1),
                unison_detune: crate::quantities::PitchCents::new(15.0).unwrap(),
                unison_spread: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                level: crate::quantities::NormalizedValue::new(0.8).unwrap(),
            },
        },
        IrNodeKind::VoiceSynth {
            settings: crate::voice::VoiceSynthSettings {
                vowel: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                formant_shift: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                breathiness: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                open_quotient: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                tilt: crate::quantities::NormalizedValue::new(0.0).unwrap(),
                vibrato_rate: crate::quantities::Hertz::new(5.5).unwrap(),
                vibrato_depth: crate::quantities::PitchCents::new(0.0).unwrap(),
                unison_voices: crate::voice::StepCount::new(1),
                unison_detune: crate::quantities::PitchCents::new(15.0).unwrap(),
                unison_spread: crate::quantities::NormalizedValue::new(0.7).unwrap(),
                level: crate::quantities::NormalizedValue::new(0.8).unwrap(),
            },
        },
        IrNodeKind::SidOscillator {
            settings: crate::voice::SidOscillatorSettings {
                noise_seed: crate::voice::SidSeed::DEFAULT,
                freq_reg: crate::voice::SidFrequencyRegister::DEFAULT,
                pw_reg: crate::voice::SidPulseWidthRegister::DEFAULT,
                seq_len: crate::voice::SidSequenceLength::DEFAULT,
                seq_rate: crate::voice::SidSequenceRate::DEFAULT,
                waveform_steps: [crate::voice::SidWaveformMask::DEFAULT; 16],
                seq_freq_mask: crate::voice::SidFrequencyMask::DEFAULT,
                frequency_steps: [crate::voice::SidFrequencyRegister::DEFAULT; 16],
                triangle: false,
                sawtooth: true,
                pulse: false,
                noise: false,
                track_pitch: true,
                test: false,
                ring_mod: false,
                hard_sync: false,
                model: crate::voice::SidModel::Mos6581,
                clock: crate::voice::SidClock::Pal,
                quality: crate::voice::SidQuality::Fast,
                dc_block: true,
                level: crate::quantities::Gain::new(1.0).unwrap(),
                glide_time: crate::quantities::Seconds::new(0.0).unwrap(),
                seq_loop: false,
            },
        },
        IrNodeKind::Oscillator {
            settings: crate::voice::OscillatorSettings {
                waveform: crate::voice::Waveform::Sawtooth,
                frequency: crate::quantities::Hertz::A4,
                detune: crate::quantities::PitchCents::ZERO,
                octave: crate::quantities::Semitones::ZERO,
                pulse_width: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                level: crate::quantities::Gain::UNITY,
                phase: crate::quantities::NormalizedValue::ZERO,
                fm_mode: crate::voice::FmMode::Exponential,
                fm_amount: crate::controller::BipolarValue::MAX,
                unison_voices: crate::voice::OscillatorUnisonCount::ONE,
                unison_detune: crate::quantities::PitchCents::new(10.0).unwrap(),
                unison_spread: crate::quantities::NormalizedValue::new(0.5).unwrap(),
                unison_phase_random: crate::quantities::NormalizedValue::ZERO,
                cross_mod_amount: crate::quantities::NormalizedValue::ZERO,
                anti_alias: crate::voice::AntiAliasMode::PolyBlep,
                glide_time: crate::quantities::Seconds::ZERO,
                seed: crate::voice::VoiceNoiseSeed::from_identity(1),
            },
        },
        IrNodeKind::MultimodeFilter {
            settings: crate::voice::MultimodeFilterSettings {
                mode: crate::voice::FilterMode::Lowpass,
                model: crate::voice::FilterModel::Standard,
                cutoff: crate::quantities::Hertz::new(2400.0).unwrap(),
                resonance: crate::quantities::NormalizedValue::new(0.24).unwrap(),
                velocity_sensitivity: crate::quantities::NormalizedValue::ZERO,
                key_tracking: crate::quantities::NormalizedValue::ZERO,
                drive: crate::quantities::Gain::UNITY,
                envelope_amount: crate::controller::BipolarValue::ZERO,
                cutoff_mod: crate::controller::BipolarValue::ZERO,
                morph: crate::quantities::NormalizedValue::ZERO,
            },
        },
        IrNodeKind::EnvelopeFollower {
            settings: crate::voice::EnvelopeFollowerSettings {
                attack: crate::quantities::Milliseconds::new(5.0).unwrap(),
                release: crate::quantities::Milliseconds::new(50.0).unwrap(),
                sensitivity: crate::quantities::NormalizedValue::new(0.5).unwrap(),
            },
        },
        IrNodeKind::MidSide {
            settings: crate::inserts::MidSideSettings {
                width: NormalizedValue::FULL,
                mid_gain: crate::quantities::Decibels::ZERO,
                side_gain: crate::quantities::Decibels::ZERO,
                rotation: crate::controller::BipolarValue::ZERO,
                mix: NormalizedValue::FULL,
            },
        },
        IrNodeKind::TiltEq {
            settings: crate::inserts::TiltEqSettings {
                tilt: crate::controller::BipolarValue::ZERO,
                center_freq: crate::quantities::Hertz::new(800.0).unwrap(),
                mix: NormalizedValue::FULL,
            },
        },
        IrNodeKind::Distortion {
            mode: crate::inserts::DistortionMode::SoftClip,
            settings: crate::inserts::DistortionSettings::default(),
        },
        IrNodeKind::Delay {
            sync_division: None,
            mode: crate::inserts::DelayMode::Mono,
            settings: crate::inserts::DelaySettings::default(),
        },
        IrNodeKind::Latency {
            frames: FrameCount::new(7),
        },
        IrNodeKind::AudioUtility {
            settings: crate::inserts::AudioUtilitySettings::default(),
        },
        IrNodeKind::Compressor {
            settings: crate::inserts::CompressorSettings::default(),
        },
        IrNodeKind::NoiseGate {
            settings: crate::inserts::NoiseGateSettings::default(),
        },
        IrNodeKind::SlewLimiter {
            settings: crate::voice::SlewLimiterSettings::default(),
        },
        IrNodeKind::SampleHold {
            settings: crate::voice::SampleHoldSettings::default(),
        },
        IrNodeKind::ClockDivider {
            settings: crate::voice::ClockDividerSettings::default(),
        },
        IrNodeKind::Attenuverter {
            settings: crate::voice::AttenuverterSettings::default(),
        },
        IrNodeKind::CombFilter {
            settings: crate::voice::CombFilterSettings::default(),
        },
        IrNodeKind::FmSynth {
            settings: crate::voice::FmSynthSettings::default(),
        },
        IrNodeKind::Amplifier,
        IrNodeKind::Monitor,
        IrNodeKind::VoiceAmplifier {
            level: crate::quantities::Gain::UNITY,
            pan: crate::controller::BipolarValue::ZERO,
            cv_bipolar: false,
        },
        IrNodeKind::VoiceOutput {
            settings: crate::output::VoiceOutputSettings {
                level: crate::quantities::Gain::UNITY,
                pan: crate::controller::BipolarValue::ZERO,
                mute: false,
            },
            limiting: crate::output::OutputLimiting::SoftKnee,
            dither: false,
        },
        IrNodeKind::StereoVelocityScaler {
            sensitivity: crate::quantities::NormalizedValue::FULL,
        },
        IrNodeKind::LaneGate {
            lane: crate::articulation::NoteLane::FIRST,
        },
        IrNodeKind::StereoMonitor,
        IrNodeKind::StereoToMono { side: None },
        IrNodeKind::Envelope {
            attack: crate::quantities::Seconds::ZERO,
            decay: crate::quantities::Seconds::ZERO,
            sustain: crate::quantities::NormalizedValue::FULL,
            release: crate::quantities::Seconds::ZERO,
            velocity_sensitivity: crate::quantities::NormalizedValue::FULL,
            shaping: crate::voice::EnvelopeShaping::LINEAR,
        },
        IrNodeKind::AuxEnvelope {
            attack: crate::quantities::Seconds::ZERO,
            decay: crate::quantities::Seconds::ZERO,
            sustain: crate::quantities::NormalizedValue::FULL,
            release: crate::quantities::Seconds::ZERO,
            velocity_sensitivity: crate::quantities::NormalizedValue::FULL,
            shaping: crate::voice::EnvelopeShaping::LINEAR,
        },
        IrNodeKind::Lfo {
            restart_on_assignment: false,
            waveform: crate::ir::LfoWaveform::Sine,
            rate: crate::quantities::Hertz::ONE,
            depth: NormalizedValue::FULL,
            phase_offset: crate::quantities::PhaseOffset::ZERO,
            polarity: crate::ir::LfoPolarity::Bipolar,
            tempo_sync: None,
            seed: None,
        },
        IrNodeKind::Filter {
            cutoff: CutoffFrequency::new(1_000.0).expect("positive"),
            resonance: Resonance::BUTTERWORTH,
        },
        IrNodeKind::Output,
    ]
}
