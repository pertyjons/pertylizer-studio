//! LFO seeds, retrigger and rate inputs.
use super::*;

#[test]
fn stage6_seeded_random_lfo_and_tempo_sync_are_partition_invariant_and_seed_sensitive() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::ir::{LfoSeed, LfoTempoSync};
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::{BeatDivision, SampleRate};
    use perty_engine::tempo::Bpm;

    assert!(BeatDivision::new(0.0).is_err());
    assert!(BeatDivision::new(-0.5).is_err());
    assert!(BeatDivision::new(f32::NAN).is_err());
    assert!(BeatDivision::new(f32::INFINITY).is_err());
    assert_eq!(BeatDivision::QUARTER.as_f32(), 1.0);

    let render_lfo = |kind: IrNodeKind, block_size: u64| -> Vec<f32> {
        let ir = modulated(
            ExecutionScope::Global,
            &[(LFO, kind)],
            &[(LFO, parameters::SINE_FREQUENCY, semitones(12.0))],
        );
        let profile = HostProfile::harness(
            SampleRate::new(48_000.0).expect("rate"),
            FrameCount::new(block_size),
            ChannelLayout::Mono,
        )
        .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .expect("plan");
        render_offline(plan, FrameCount::new(2048), PlanPosition::ZERO, &[]).expect("render")
    };

    for waveform in [LfoWaveform::SampleAndHold, LfoWaveform::SmoothRandom] {
        let seeded = |seed: u32| IrNodeKind::Lfo {
            restart_on_assignment: false,
            waveform,
            rate: hz(25.0),
            depth: NormalizedValue::FULL,
            phase_offset: PhaseOffset::ZERO,
            polarity: LfoPolarity::Bipolar,
            tempo_sync: None,
            seed: Some(LfoSeed::new(seed)),
        };
        let a = seeded(11);
        let b = seeded(29);
        let ref_a = render_lfo(a, 64);
        let ref_b = render_lfo(b, 64);
        assert_ne!(bits(&ref_a), bits(&ref_b), "{waveform:?} must respect seed");
        for block_size in [37_u64, 256, 512] {
            assert_eq!(
                bits(&render_lfo(a, block_size)),
                bits(&ref_a),
                "{waveform:?} drifted at block_size {block_size}"
            );
        }
    }

    let synced = |division: BeatDivision| IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Sine,
        rate: hz(99.0),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: Some(LfoTempoSync::new(Bpm::new(120.0).expect("bpm"), division)),
        seed: None,
    };
    let synced_quarter = synced(BeatDivision::QUARTER);
    let synced_sixteenth = synced(BeatDivision::new(0.25).expect("div"));
    let free_2hz = lfo(LfoWaveform::Sine, 2.0);
    let ref_sync = render_lfo(synced_quarter, 64);
    let ref_fast = render_lfo(synced_sixteenth, 64);
    let ref_free = render_lfo(free_2hz, 64);
    assert_ne!(
        bits(&ref_sync),
        bits(&ref_fast),
        "sync_division must change synced LFO frequency"
    );
    let max_err = ref_sync
        .iter()
        .zip(ref_free.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_err < 1e-4,
        "120 BPM quarter-beat sync should match 2 Hz sine from PlanPosition::ZERO, max_err={max_err}"
    );
    for block_size in [37_u64, 256, 512] {
        assert_eq!(
            bits(&render_lfo(synced_quarter, block_size)),
            bits(&ref_sync),
            "tempo_sync drifted at block_size {block_size}"
        );
    }
}

#[test]
fn stage8_lfo_retrigger_and_rate_cv_inputs() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::SampleRate;

    let render_lfo_signal = |lfo_kind: IrNodeKind,
                             gate_node: Option<IrNodeKind>,
                             rate_cv_node: Option<IrNodeKind>,
                             frames: u64|
     -> Vec<f32> {
        let mut builder = GraphIr::builder()
            .node(
                CONSTANT,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(LFO, lfo_kind, ExecutionScope::Global)
            .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Global)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (CONSTANT, PortId::FIRST),
                (AMPLIFIER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (LFO, PortId::FIRST),
                (AMPLIFIER, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
        if let Some(gate) = gate_node {
            const GATE: NodeId = NodeId::new(100);
            builder = builder.node(GATE, gate, ExecutionScope::Global).connect(
                (GATE, PortId::FIRST),
                (LFO, PortId::new(0)),
                SignalDomain::Control,
            );
        }
        if let Some(cv) = rate_cv_node {
            const CV: NodeId = NodeId::new(101);
            builder = builder.node(CV, cv, ExecutionScope::Global).connect(
                (CV, PortId::FIRST),
                (LFO, PortId::new(1)),
                SignalDomain::Control,
            );
        }
        let ir = builder.build().expect("valid graph");
        let prof = HostProfile::harness(
            SampleRate::new(48_000.0).expect("rate"),
            FrameCount::new(64),
            ChannelLayout::Mono,
        )
        .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("plan");
        render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &[]).expect("render")
    };

    // 1. Retrigger rising edge restarts saw LFO phase when `restart_on_assignment` is enabled.
    let retrigger_lfo = |enabled: bool| IrNodeKind::Lfo {
        restart_on_assignment: enabled,
        waveform: LfoWaveform::Sawtooth,
        rate: hz(10.0),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Unipolar,
        tempo_sync: None,
        seed: None,
    };
    let gate_lfo = IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Square,
        rate: hz(120.0),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::new(0.25).expect("offset"),
        polarity: LfoPolarity::Unipolar,
        tempo_sync: None,
        seed: None,
    };
    let free = render_lfo_signal(retrigger_lfo(false), Some(gate_lfo), None, 2048);
    let free_unpatched = render_lfo_signal(retrigger_lfo(false), None, None, 2048);
    assert_eq!(
        bits(&free),
        bits(&free_unpatched),
        "retrigger input must be ignored when retrigger_enabled is false"
    );
    let retrig = render_lfo_signal(retrigger_lfo(true), Some(gate_lfo), None, 2048);
    assert_ne!(
        bits(&retrig),
        bits(&free),
        "retrigger rising edge must reset LFO phase when retrigger_enabled is true"
    );
    // Repeated retriggers at 120 Hz keep a 10 Hz sawtooth far below its free peak.
    let retrig_peak = retrig.iter().copied().fold(0.0_f32, f32::max);
    let free_peak = free.iter().copied().fold(0.0_f32, f32::max);
    assert!(
        retrig_peak < free_peak * 0.5,
        "retriggered saw peak {retrig_peak} should stay well below free peak {free_peak}"
    );

    // 2. Rate CV scales LFO speed by 2^(clamp(cv, -1, 1) * 2).
    let base_lfo = lfo(LfoWaveform::Sawtooth, 20.0);
    let nominal = render_lfo_signal(base_lfo, None, None, 512);
    let fast_cv = IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Square,
        rate: hz(0.01),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Unipolar,
        tempo_sync: None,
        seed: None,
    };
    let faster = render_lfo_signal(base_lfo, None, Some(fast_cv), 512);
    assert_ne!(
        bits(&nominal),
        bits(&faster),
        "positive rate_cv must accelerate LFO phase"
    );
    // At frame 100 (before wrap at 4x rate = 80 Hz -> 600 samples/period), slope is 4x nominal.
    let delta_nom = nominal[100] - nominal[0];
    let delta_fast = faster[100] - faster[0];
    let ratio = delta_fast / delta_nom;
    assert!(
        (ratio - 4.0).abs() < 1e-3,
        "rate_cv = +1.0 must produce 4x phase advance, got ratio {ratio}"
    );
}

#[test]
fn stage8_kinetic_modulator_vel_and_acc_auxiliary_outputs() {
    use perty_engine::compile::{RenderConfig, compile};
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::{MidiNote, SampleRate, Velocity};
    use perty_engine::voice::{EasingCurve, KineticLoopMode, KineticModulatorSettings};

    let render_port = |port: PortId| -> Vec<f32> {
        const KIN: NodeId = NodeId::new(110);
        let ir = GraphIr::builder()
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
                KIN,
                IrNodeKind::KineticModulator {
                    settings: KineticModulatorSettings {
                        curve: EasingCurve::QuadOut,
                        duration: Seconds::new(0.05).expect("sec"),
                        overshoot: NormalizedValue::ZERO,
                        loop_mode: KineticLoopMode::OneShot,
                        bipolar: false,
                        retrigger: true,
                    },
                },
                ExecutionScope::Voice,
            )
            .node(
                CONSTANT,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Voice,
            )
            .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (ENVELOPE, PortId::FIRST),
                (KIN, PortId::FIRST),
                SignalDomain::Control,
            )
            .connect(
                (CONSTANT, PortId::FIRST),
                (AMPLIFIER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (KIN, port),
                (AMPLIFIER, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .declaring(common::compiled_notes(1))
            .build()
            .expect("valid graph");
        let prof = HostProfile::harness(
            SampleRate::new(48_000.0).expect("rate"),
            FrameCount::new(64),
            ChannelLayout::Mono,
        )
        .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("plan");
        let slot = plan.resolve_note(ENVELOPE).expect("gate");
        let events = [OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(60).expect("key"),
                velocity: Velocity::FULL,
            },
        )];
        render_offline(plan, FrameCount::new(1024), PlanPosition::ZERO, &events).expect("render")
    };

    let pos = render_port(PortId::new(0));
    let vel = render_port(PortId::new(1));
    let acc = render_port(PortId::new(2));
    assert!(pos.iter().all(|s| s.is_finite()));
    assert!(
        vel.iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
    );
    assert!(
        acc.iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
    );
    // QuadOut: pos increases toward 1, vel is positive and decreasing, acc is negative.
    assert!(pos[500] > pos[10]);
    assert!(vel[10] > 0.1 && vel[500] < vel[10]);
    assert!(acc[10] < -0.1);
}
