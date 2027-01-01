//! Pan, level and layered parameter sources.
use super::*;

#[test]
fn stage8_voice_amplifier_pan_and_oscillator_level_modulation() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::controller::BipolarValue;
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::{Gain, MidiNote, PitchCents, SampleRate, Semitones, Velocity};
    use perty_engine::voice::{
        AntiAliasMode, FmMode, OscillatorSettings, OscillatorUnisonCount, VoiceNoiseSeed, Waveform,
    };

    let prof = HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(64),
        ChannelLayout::Stereo,
    )
    .expect("profile");

    // 1. VoiceAmplifier pan modulation via BipolarAdditive shifts stereo L/R balance.
    let render_pan = |pan_mod: Option<f32>| -> Vec<f32> {
        const STEREO_OUT: NodeId = NodeId::new(115);
        let mut builder = GraphIr::builder()
            .node(
                CONSTANT,
                IrNodeKind::Constant {
                    level: Amplitude::new(0.5).expect("amp"),
                },
                ExecutionScope::Global,
            )
            .node(
                AMPLIFIER,
                IrNodeKind::VoiceAmplifier {
                    level: perty_engine::quantities::Gain::UNITY,
                    pan: BipolarValue::ZERO,
                    cv_bipolar: false,
                },
                ExecutionScope::Global,
            )
            .node(
                STEREO_OUT,
                IrNodeKind::VoiceOutput {
                    settings: perty_engine::output::VoiceOutputSettings {
                        level: perty_engine::quantities::Gain::UNITY,
                        pan: BipolarValue::ZERO,
                        mute: false,
                    },
                    limiting: perty_engine::output::OutputLimiting::Unbounded,
                    dither: false,
                },
                ExecutionScope::Global,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (CONSTANT, PortId::FIRST),
                (AMPLIFIER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (AMPLIFIER, PortId::new(1)),
                (STEREO_OUT, PortId::new(1)),
                SignalDomain::Audio,
            )
            .connect(
                (AMPLIFIER, PortId::new(2)),
                (STEREO_OUT, PortId::new(2)),
                SignalDomain::Audio,
            )
            .connect(
                (STEREO_OUT, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
        if let Some(amount) = pan_mod {
            builder = builder
                .node(
                    LFO,
                    IrNodeKind::Lfo {
                        restart_on_assignment: false,
                        waveform: LfoWaveform::Square,
                        rate: hz(0.01),
                        depth: NormalizedValue::FULL,
                        phase_offset: PhaseOffset::ZERO,
                        polarity: LfoPolarity::Unipolar,
                        tempo_sync: None,
                        seed: None,
                    },
                    ExecutionScope::Global,
                )
                .modulate(
                    (LFO, PortId::FIRST),
                    (
                        AMPLIFIER,
                        common::setting(perty_engine::node::NodeKindId::VoiceAmplifier, "pan"),
                    ),
                    depth(ModulationUnit::Bipolar, amount),
                );
        }
        let ir = builder.build().expect("valid");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("plan");
        render_offline(plan, FrameCount::new(128), PlanPosition::ZERO, &[]).expect("render")
    };
    let centered = render_pan(None);
    let panned_right = render_pan(Some(1.0));
    let panned_left = render_pan(Some(-1.0));
    // Centered: L == R; hard right: L ~ 0, R ~ 0.5 * cos(pi/4); hard left: L ~ 0.5 * cos(pi/4), R ~ 0.
    assert!((centered[0] - centered[1]).abs() < 1e-6);
    assert!(panned_right[0].abs() < 1e-4 && panned_right[1] > 0.3);
    assert!(panned_left[0] > 0.3 && panned_left[1].abs() < 1e-4);

    // 2. The level of an oscillator moves in decibels, so silence stays silent.
    let render_osc = |base_level: f32, mod_amount: Option<f32>| -> Vec<f32> {
        let mut builder = GraphIr::builder()
            .node(
                ENVELOPE,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.1).expect("sec"),
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(
                SOURCE,
                IrNodeKind::Oscillator {
                    settings: OscillatorSettings {
                        waveform: Waveform::Sine,
                        frequency: hz(440.0),
                        detune: PitchCents::ZERO,
                        octave: Semitones::ZERO,
                        pulse_width: NormalizedValue::new(0.5).expect("pw"),
                        level: Gain::new(base_level).expect("gain"),
                        phase: NormalizedValue::ZERO,
                        fm_mode: FmMode::Exponential,
                        fm_amount: BipolarValue::ZERO,
                        unison_voices: OscillatorUnisonCount::ONE,
                        unison_detune: PitchCents::ZERO,
                        unison_spread: NormalizedValue::ZERO,
                        unison_phase_random: NormalizedValue::ZERO,
                        cross_mod_amount: NormalizedValue::ZERO,
                        anti_alias: AntiAliasMode::PolyBlep,
                        glide_time: Seconds::ZERO,
                        seed: VoiceNoiseSeed::from_identity(1),
                    },
                },
                ExecutionScope::Voice,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
        if let Some(amount) = mod_amount {
            builder = builder
                .node(
                    LFO,
                    IrNodeKind::Lfo {
                        restart_on_assignment: false,
                        waveform: LfoWaveform::Square,
                        rate: hz(0.01),
                        depth: NormalizedValue::FULL,
                        phase_offset: PhaseOffset::ZERO,
                        polarity: LfoPolarity::Unipolar,
                        tempo_sync: None,
                        seed: None,
                    },
                    ExecutionScope::Global,
                )
                .modulate(
                    (LFO, PortId::FIRST),
                    (
                        SOURCE,
                        common::setting(perty_engine::node::NodeKindId::Oscillator, "level"),
                    ),
                    depth(ModulationUnit::Decibels, amount),
                );
        }
        let ir = builder
            .tuning(
                ExecutionScope::Voice,
                perty_engine::tuning::PreparedTuning::equal_temperament().expect("12tet"),
            )
            .declaring(common::compiled_notes(1))
            .build()
            .expect("valid");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("plan");
        let slot = plan.resolve_note(ENVELOPE).expect("gate");
        let events = [OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(69).expect("A4"),
                velocity: Velocity::FULL,
            },
        )];
        render_offline(plan, FrameCount::new(256), PlanPosition::ZERO, &events).expect("render")
    };
    let silent = render_osc(0.0, Some(24.0));
    assert!(silent.iter().all(|&s| s == 0.0));
    let peak = |samples: Vec<f32>| samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    let lifted = peak(render_osc(0.25, Some(6.0206)));
    assert!(
        (lifted - 0.5).abs() < 0.02,
        "expected ~0.5 peak, got {lifted}"
    );
}

#[test]
fn stage8_parameter_source_modulation_layers_and_validation() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::{CutoffFrequency, Resonance, SampleRate};
    use perty_engine::script::ParameterRead;

    let prof = HostProfile::harness(
        SampleRate::new(48_000.0).expect("rate"),
        FrameCount::new(64),
        ChannelLayout::Mono,
    )
    .expect("profile");

    // Source parameter: the depth of LFO (default 0.5), modulated by SECOND_LFO (+0.4) and optionally overridden.
    // Target: SINE_FREQUENCY modulated by Parameter(LFO, depth, layer).
    let render_layer = |read: ParameterRead, override_depth: Option<f32>| -> Vec<f32> {
        let ir = GraphIr::builder()
            .node(SOURCE, sine(), ExecutionScope::Global)
            .node(
                LFO,
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Sine,
                    rate: hz(2.0),
                    depth: NormalizedValue::new(0.5).expect("depth"),
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(
                SECOND_LFO,
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Square,
                    rate: hz(0.01),
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Unipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .modulate(
                (SECOND_LFO, PortId::FIRST),
                (LFO, lfo_setting("depth")),
                depth(ModulationUnit::Normalized, 0.4),
            )
            .modulate_from_parameter(
                (LFO, lfo_setting("depth")),
                read,
                (SOURCE, parameters::SINE_FREQUENCY),
                semitones(12.0),
            )
            .build()
            .expect("valid");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("plan");
        let mut events = Vec::new();
        if let Some(val) = override_depth {
            let slot = plan
                .resolve_parameter(LFO, lfo_setting("depth"))
                .expect("lfo depth slot");
            events.push(OfflineEvent::new(
                SampleTime::ZERO,
                CompiledPayload::SetParameter {
                    slot,
                    value: ParameterValue::new(val).expect("val"),
                },
            ));
        }
        render_offline(plan, FrameCount::new(512), PlanPosition::ZERO, &events).expect("render")
    };

    let base_no_override = render_layer(ParameterRead::Base, None);
    let base_with_override = render_layer(ParameterRead::Base, Some(0.9));
    let auto_with_override = render_layer(ParameterRead::Automated, Some(0.9));
    let prev_resolved = render_layer(ParameterRead::PreviousResolved, None);
    // Base reads authored base (0.5) even when an automated override is present.
    assert_eq!(bits(&base_no_override), bits(&base_with_override));
    // Automated sees the SetParameter override (0.9) and differs from Base (0.5).
    assert_ne!(bits(&base_with_override), bits(&auto_with_override));
    // PreviousResolved sees the modulated LFO depth (0.5 + 0.4 = 0.9) from quantum 1 onward.
    assert_ne!(bits(&base_no_override), bits(&prev_resolved));

    // Self-modulation via PreviousResolved compiles without cycle error.
    let self_mod_ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(
            FILTER,
            IrNodeKind::Filter {
                cutoff: CutoffFrequency::new(1000.0).expect("cutoff"),
                resonance: Resonance::new(0.5).expect("res"),
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (FILTER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (FILTER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate_from_parameter(
            (FILTER, parameters::FILTER_RESONANCE),
            ParameterRead::PreviousResolved,
            (FILTER, parameters::FILTER_RESONANCE),
            depth(ModulationUnit::Physical, 0.25),
        )
        .build()
        .expect("self-mod valid");
    assert!(
        compile(&self_mod_ir, &RenderConfig::new(prof))
            .into_plan()
            .is_ok()
    );

    // Validation refuses unknown source parameter and Voice -> Global scope crossing.
    let unknown_param_ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate_from_parameter(
            (SOURCE, perty_engine::ir::ParameterId::new(99)),
            ParameterRead::Base,
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(12.0),
        )
        .build()
        .expect("ir");
    assert!(
        compile(&unknown_param_ir, &RenderConfig::new(prof))
            .into_plan()
            .is_err()
    );

    let cross_scope_ir = GraphIr::builder()
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate_from_parameter(
            (ENVELOPE, envelope_setting("sustain")),
            ParameterRead::Base,
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(12.0),
        )
        .build()
        .expect("ir");
    assert!(
        compile(&cross_scope_ir, &RenderConfig::new(prof))
            .into_plan()
            .is_err()
    );
}
