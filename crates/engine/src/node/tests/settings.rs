//! Refused settings and mismatched declarations.
use super::*;

#[test]
fn voice_modules_and_inserts_refuse_out_of_range_settings_before_rendering() {
    let ir = sampler_fixture();
    let rate = SampleRate::new(48_000.0).expect("sample rate");
    let mut context = PrepareContext {
        base_rate: rate,
        rate,
        ir: &ir,
        samples: &[],
        plan: crate::plan::PlanId::FILL,
        tuning: None,
        sampler_maps: &mut Vec::new(),
        sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
    };
    let node = NodeId::new(0);
    let smallest_tempo = crate::tempo::Bpm::new(f64::from(f32::from_bits(1))).unwrap();
    for mut kind in every_kind() {
        match &mut kind {
            IrNodeKind::RandomGates { settings } => settings.tempo = smallest_tempo,
            IrNodeKind::TuringMachine { settings } => settings.tempo = smallest_tempo,
            IrNodeKind::Euclidean { settings } => settings.tempo = smallest_tempo,
            _ => continue,
        }
        assert!(prepare(node, kind, &mut context).is_ok());
    }
    // V1 retains these saved values beyond the advertised knob ranges.
    for mut kind in every_kind() {
        match &mut kind {
            IrNodeKind::PadSynth { settings } => {
                settings.base_freq = crate::quantities::Hertz::new(3000.0).unwrap()
            }
            IrNodeKind::GranularOsc { settings } => {
                settings.grain_size = crate::quantities::Milliseconds::new(2.0).unwrap();
                settings.level = crate::quantities::Gain::new(-0.5).unwrap();
            }
            IrNodeKind::MathOscillator { settings } => {
                settings.level = crate::quantities::Gain::new(-0.5).unwrap()
            }
            IrNodeKind::SidOscillator { settings } => {
                settings.level = crate::quantities::Gain::new(-0.5).unwrap()
            }
            IrNodeKind::Fof { settings } => {
                settings.vibrato_rate = crate::quantities::Hertz::new(13.0).unwrap()
            }
            IrNodeKind::VoiceSynth { settings } => {
                settings.unison_detune = crate::quantities::PitchCents::new(51.0).unwrap()
            }
            _ => continue,
        }
        assert!(prepare(node, kind, &mut context).is_ok(), "{kind:?}");
    }
    let mut checked = 0;
    let mut unit_checked = 0;
    let mut refuses = |kind, rate, field| {
        context.rate = rate;
        assert!(
            matches!(prepare(node, kind, &mut context),
            Err(CompileError::NodeNotPreparable { node: id, fault: PreparationFault::InsertRange { field: actual } })
            if id == node && actual == field),
            "{kind:?}: {field}"
        );
        checked += 1;
    };
    let low_rate = SampleRate::new(16.0).unwrap();
    let high_rate = SampleRate::new(SampleRate::MAX_SUPPORTED.as_f32() * 2.0).unwrap();
    let invalid_feedback = crate::controller::BipolarValue::new(1.0).unwrap();
    macro_rules! refuses_field {
        ($kind:ident, $settings:ident, $field:ident, $value:expr) => {{
            let mut invalid = $settings;
            invalid.$field = $value;
            refuses(
                IrNodeKind::$kind { settings: invalid },
                rate,
                stringify!($field),
            );
        }};
    }
    for kind in every_kind() {
        match kind {
            IrNodeKind::SpatialPanner { .. } => {
                assert!(crate::quantities::NormalizedValue::new(f32::NAN).is_err());
                unit_checked += 1;
            }
            IrNodeKind::VectorMixer { .. } => {
                assert!(crate::controller::BipolarValue::new(f32::NAN).is_err());
                unit_checked += 1;
            }
            IrNodeKind::MathOscillator { settings } => refuses_field!(
                MathOscillator,
                settings,
                frequency,
                crate::quantities::Hertz::new(25_000.0).unwrap()
            ),
            IrNodeKind::TuringMachine { mut settings } => {
                for length in [0, 10, 17, 255] {
                    settings.length = crate::voice::StepCount::new(length);
                    refuses(
                        IrNodeKind::TuringMachine { settings },
                        rate,
                        "Turing register length",
                    );
                }
            }
            IrNodeKind::PadSynth { .. } => {
                assert!(crate::quantities::NormalizedValue::new(f32::NAN).is_err());
                unit_checked += 1;
            }
            IrNodeKind::SpectralBlur { .. } => {
                assert!(crate::quantities::NormalizedValue::new(f32::NAN).is_err());
                unit_checked += 1;
            }
            IrNodeKind::PhaseVocoder { .. } => {
                assert!(crate::quantities::NormalizedValue::new(f32::NAN).is_err());
                unit_checked += 1;
            }
            IrNodeKind::SubOscillator { settings } => {
                refuses_field!(
                    SubOscillator,
                    settings,
                    level,
                    crate::quantities::Gain::new(1.1).unwrap()
                );
            }
            IrNodeKind::AdditiveOsc { .. } => {
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::RingMod { settings } => {
                refuses_field!(
                    RingMod,
                    settings,
                    carrier_freq,
                    crate::quantities::Hertz::new(0.0).unwrap()
                )
            }
            IrNodeKind::BodyResonance { settings } => {
                refuses_field!(
                    BodyResonance,
                    settings,
                    freq,
                    crate::quantities::Hertz::new(-1.0).unwrap()
                )
            }
            IrNodeKind::MechanicalNoise { settings } => {
                assert!(crate::quantities::Milliseconds::new(-1.0).is_err());
                unit_checked += 1;
                refuses_field!(
                    MechanicalNoise,
                    settings,
                    cutoff,
                    crate::quantities::Hertz::new(-1.0).unwrap()
                );
                assert!(crate::quantities::Gain::new(f32::NAN).is_err());
                unit_checked += 1;
            }
            IrNodeKind::LadderFilter { settings } => {
                refuses_field!(
                    LadderFilter,
                    settings,
                    cutoff,
                    crate::quantities::Hertz::new(19.0).unwrap()
                );
                assert!(crate::quantities::Gain::new(f32::INFINITY).is_err());
                unit_checked += 1;
                refuses(kind, low_rate, "sample rate");
            }
            IrNodeKind::FormantFilter { settings } => {
                refuses_field!(
                    FormantFilter,
                    settings,
                    cutoff,
                    crate::quantities::Hertz::new(199.0).unwrap()
                );
                refuses(kind, low_rate, "sample rate");
            }
            IrNodeKind::EnvelopeFollower { settings } => {
                refuses_field!(
                    EnvelopeFollower,
                    settings,
                    attack,
                    crate::quantities::Milliseconds::new(0.0).unwrap()
                );
                refuses_field!(
                    EnvelopeFollower,
                    settings,
                    release,
                    crate::quantities::Milliseconds::new(0.0).unwrap()
                );
            }
            IrNodeKind::DriftGenerator { settings } => {
                refuses_field!(
                    DriftGenerator,
                    settings,
                    rate,
                    crate::quantities::Hertz::new(0.0).unwrap()
                )
            }
            IrNodeKind::Phaser { settings } => {
                refuses_field!(
                    Phaser,
                    settings,
                    rate,
                    crate::quantities::Hertz::new(0.01).unwrap()
                );
                refuses_field!(Phaser, settings, feedback, invalid_feedback);
                refuses_field!(
                    Phaser,
                    settings,
                    center_freq,
                    crate::quantities::Hertz::new(50.0).unwrap()
                );
                refuses(kind, low_rate, "sample rate");
            }
            IrNodeKind::Univibe { settings } => {
                refuses_field!(
                    Univibe,
                    settings,
                    rate,
                    crate::quantities::Hertz::new(10.1).unwrap()
                );
                refuses_field!(Univibe, settings, feedback, NormalizedValue::FULL);
                refuses(kind, low_rate, "sample rate");
            }
            IrNodeKind::Flanger { settings } => {
                refuses_field!(
                    Flanger,
                    settings,
                    rate,
                    crate::quantities::Hertz::new(0.01).unwrap()
                );
                refuses_field!(Flanger, settings, feedback, invalid_feedback);
                refuses_field!(
                    Flanger,
                    settings,
                    delay,
                    crate::quantities::Milliseconds::new(0.01).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::EnsembleChorus { settings } => {
                refuses_field!(
                    EnsembleChorus,
                    settings,
                    rate,
                    crate::quantities::Hertz::new(0.1).unwrap()
                );
                refuses_field!(
                    EnsembleChorus,
                    settings,
                    depth,
                    crate::quantities::Milliseconds::new(3.0).unwrap()
                );
                refuses_field!(
                    EnsembleChorus,
                    settings,
                    base_delay,
                    crate::quantities::Milliseconds::new(24.0).unwrap()
                );
                refuses_field!(
                    EnsembleChorus,
                    settings,
                    voices,
                    crate::inserts::NodeVoiceCount::new(4)
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::TransientShaper { settings } => {
                refuses_field!(
                    TransientShaper,
                    settings,
                    attack,
                    crate::quantities::Decibels::new(25.0).unwrap()
                );
                refuses_field!(
                    TransientShaper,
                    settings,
                    window,
                    crate::quantities::Milliseconds::new(0.5).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::CrossoverSplitter { settings } => {
                refuses_field!(
                    CrossoverSplitter,
                    settings,
                    frequency,
                    crate::quantities::Hertz::new(19.0).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
                refuses(kind, SampleRate::new(4.0).unwrap(), "sample rate");
            }
            IrNodeKind::FrequencyShifter { settings } => {
                refuses_field!(
                    FrequencyShifter,
                    settings,
                    shift,
                    crate::quantities::Hertz::new(1001.0).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::ModalResonator { settings } => {
                refuses_field!(
                    ModalResonator,
                    settings,
                    base_note,
                    crate::quantities::MidiNote::new(20).unwrap()
                );
                refuses_field!(
                    ModalResonator,
                    settings,
                    modes,
                    crate::inserts::NodeVoiceCount::new(3)
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::BbdDelay { settings } => {
                refuses_field!(
                    BbdDelay,
                    settings,
                    time,
                    crate::quantities::Seconds::new(0.005).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::ReverseGateReverb { settings } => {
                refuses_field!(
                    ReverseGateReverb,
                    settings,
                    window,
                    crate::quantities::Milliseconds::new(1.0).unwrap()
                );
                refuses_field!(
                    ReverseGateReverb,
                    settings,
                    threshold,
                    crate::quantities::Decibels::new(-65.0).unwrap()
                );
                refuses_field!(
                    ReverseGateReverb,
                    settings,
                    gate_time,
                    crate::quantities::Milliseconds::new(5.0).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::GranularFx { settings } => {
                refuses_field!(
                    GranularFx,
                    settings,
                    buffer,
                    crate::quantities::Seconds::new(5.0).unwrap()
                );
                refuses_field!(
                    GranularFx,
                    settings,
                    grain_size,
                    crate::quantities::Milliseconds::new(1.0).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
                refuses(kind, SampleRate::new(4.0).unwrap(), "sample rate");
            }
            IrNodeKind::ShimmerReverb { settings } => {
                refuses_field!(
                    ShimmerReverb,
                    settings,
                    pre_delay,
                    crate::quantities::Seconds::new(1.0).unwrap()
                );
                refuses_field!(
                    ShimmerReverb,
                    settings,
                    pitch,
                    crate::quantities::Semitones::new(30.0).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
            }
            IrNodeKind::Vocoder { settings } => {
                assert!(crate::quantities::Milliseconds::new(f32::NAN).is_err());
                unit_checked += 1;
                refuses_field!(
                    Vocoder,
                    settings,
                    window_size,
                    crate::quantities::Milliseconds::new(4.99).unwrap()
                );
                refuses_field!(
                    Vocoder,
                    settings,
                    window_size,
                    crate::quantities::Milliseconds::new(50.01).unwrap()
                );
                refuses(kind, high_rate, "sample rate");
            }
            _ => {}
        }
    }
    assert_eq!(checked + unit_checked, 69);
}

#[test]
fn prepare_compressor_rejects_mismatched_kind_and_declarations_match_phase2() {
    let ir = crate::ir::GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Output,
            crate::ir::ExecutionScope::Global,
        )
        .build()
        .expect("empty output graph");
    let mut sampler_maps = Vec::new();
    let mut sampler_preparation = crate::sample::preparation::NativeSamplerPreparation;
    let mut ctx = PrepareContext {
        base_rate: SampleRate::DVD_QUALITY,
        rate: SampleRate::DVD_QUALITY,
        ir: &ir,
        samples: &[],
        plan: crate::plan::PlanId::FILL,
        tuning: None,
        sampler_maps: &mut sampler_maps,
        sampler_preparation: &mut sampler_preparation,
    };
    let err = prepare_compressor(NodeId::new(9), IrNodeKind::Silence, &mut ctx)
        .expect_err("prepare_compressor must reject a mismatched IrNodeKind");
    assert!(matches!(
        err,
        CompileError::DeclaredForAnotherKind { node } if node == NodeId::new(9)
    ));
    assert!(
        NOISE.controls.is_empty(),
        "NOISE must not declare unused controls"
    );
    assert!(
        SPECTRAL_BLUR.controls.iter().any(|spec| {
            spec.parameter == crate::ir::parameters::SPECTRAL_BLUR_FREEZE
                && spec.rate == ControlRate::Quantum
                && spec.smoothing == Smoothing::None
                && spec.law == ModulationLaw::ThresholdedBoolean
        }),
        "SPECTRAL_BLUR must declare quantum-rate freeze control"
    );
    assert!(
        GRANULAR_FX.controls.iter().any(|spec| {
            spec.parameter == crate::ir::parameters::GRANULAR_FX_FREEZE
                && spec.rate == ControlRate::Quantum
                && spec.smoothing == Smoothing::None
                && spec.law == ModulationLaw::ThresholdedBoolean
        }),
        "GRANULAR_FX must declare quantum-rate freeze control"
    );
}
