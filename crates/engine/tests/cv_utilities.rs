//! Stage 2B integration tests: sample-accurate CV utilities (SlewLimiter, SampleHold,
//! ClockDivider, Attenuverter) and shared prepass eligibility (`node::runs_ahead`).

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::controller::BipolarValue;
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrNodeKind, LfoPolarity, LfoWaveform, NodeId, PortId, SignalDomain,
};
use perty_engine::node::runs_ahead;
use perty_engine::offline::render_offline;
use perty_engine::profile::HostProfile;
use perty_engine::quantities::{
    Amplitude, ChannelLayout, Gain, Hertz, Milliseconds, NormalizedValue, PhaseOffset, SampleRate,
};
use perty_engine::time::{FrameCount, PlanPosition};
use perty_engine::voice::{
    AttenuverterSettings, ClockDividerSettings, SampleHoldMode, SampleHoldSettings,
    SampleHoldSource, SlewLimiterSettings, SlewShape, StepCount, VoiceNoiseSeed,
};

fn render_control(ir: &GraphIr, rate_hz: f32, frames: u64) -> Vec<f32> {
    let profile = HostProfile::harness(
        SampleRate::new(rate_hz).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let plan = compile(ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let stereo = render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &[]).unwrap();
    stereo.into_iter().step_by(2).collect()
}

/// Render a control node's output by multiplying a unity audio constant by the CV signal.
fn tap_control(builder: perty_engine::ir::GraphIrBuilder, source: NodeId) -> GraphIr {
    builder
        .node(
            NodeId::new(90),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(91),
            IrNodeKind::Amplifier,
            ExecutionScope::Global,
        )
        .node(NodeId::new(92), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(90), PortId::FIRST),
            (NodeId::new(91), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (source, PortId::FIRST),
            (NodeId::new(91), perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (NodeId::new(91), PortId::FIRST),
            (NodeId::new(92), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}

#[test]
fn runs_ahead_matches_actual_prepass_eligibility() {
    assert!(runs_ahead(IrNodeKind::SlewLimiter {
        settings: SlewLimiterSettings::default()
    }));
    assert!(runs_ahead(IrNodeKind::SampleHold {
        settings: SampleHoldSettings::default()
    }));
    assert!(runs_ahead(IrNodeKind::ClockDivider {
        settings: ClockDividerSettings::default()
    }));
    assert!(runs_ahead(IrNodeKind::Attenuverter {
        settings: AttenuverterSettings::default()
    }));
    assert!(runs_ahead(IrNodeKind::ControlMixer {
        settings: perty_engine::voice::MixerSettings {
            input_levels: [Gain::UNITY; 8],
            master: Gain::UNITY,
            mute: false,
            limiter_enabled: false,
        }
    }));
    assert!(runs_ahead(IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Sine,
        rate: Hertz::new(1.0).unwrap(),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    }));
    // Audio-input or sample-rate trigger nodes must NOT run ahead.
    assert!(!runs_ahead(IrNodeKind::EnvelopeFollower {
        settings: perty_engine::voice::EnvelopeFollowerSettings {
            attack: Milliseconds::new(10.0).unwrap(),
            release: Milliseconds::new(50.0).unwrap(),
            sensitivity: NormalizedValue::FULL,
        }
    }));
}

#[test]
fn slew_limiter_linear_exponential_and_link() {
    let run = |shape: SlewShape, rise: f32, fall: f32, link: bool| {
        let ir = tap_control(
            GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::ControlConstant {
                        value: NormalizedValue::FULL,
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(2),
                    IrNodeKind::SlewLimiter {
                        settings: SlewLimiterSettings {
                            rise: Milliseconds::new(rise).unwrap(),
                            fall: Milliseconds::new(fall).unwrap(),
                            link,
                            shape,
                        },
                    },
                    ExecutionScope::Global,
                )
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(2), PortId::FIRST),
                    SignalDomain::Control,
                ),
            NodeId::new(2),
        );
        render_control(&ir, 48_000.0, 2_400)
    };

    // Linear 10 ms rise = 480 samples to reach 1.0 -> at sample 239 (240th sample) should be 0.5.
    let lin = run(SlewShape::Linear, 10.0, 100.0, false);
    assert!(
        (lin[239] - 0.5).abs() < 0.01,
        "linear midpoint {}",
        lin[239]
    );
    assert!((lin[480] - 1.0).abs() < 1e-4, "linear settled {}", lin[480]);

    // Exponential 10 ms RC time constant -> at 1*tau (480 samples), reaches 1 - 1/e (~0.6321).
    let exp = run(SlewShape::Exponential, 10.0, 100.0, false);
    assert!(
        (exp[479] - (1.0 - (-1.0_f32).exp())).abs() < 0.01,
        "exp 1*tau {}",
        exp[479]
    );

    // Zero rise time passes step immediately on sample 0.
    let instant = run(SlewShape::Exponential, 0.0, 0.0, true);
    assert_eq!(instant[0], 1.0);
}

#[test]
fn sample_hold_preserves_silence_on_unpatched_input_and_samples_deterministic_noise() {
    // 1. Default Input mode with unpatched input stays strictly 0.0 (SOUND-INV-011).
    let silent_ir = tap_control(
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Square,
                    rate: Hertz::new(20.0).unwrap(),
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::SampleHold {
                    settings: SampleHoldSettings::default(),
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::new(1)),
                SignalDomain::Control,
            ),
        NodeId::new(2),
    );
    let silent = render_control(&silent_ir, 48_000.0, 4_800);
    assert!(silent.iter().all(|&v| v == 0.0));

    // 2. Noise mode with deterministic seed produces repeatable non-zero stepped values.
    let run_noise = |seed: u32, mode: SampleHoldMode| {
        let ir = tap_control(
            GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::Lfo {
                        restart_on_assignment: false,
                        waveform: LfoWaveform::Square,
                        rate: Hertz::new(20.0).unwrap(),
                        depth: NormalizedValue::FULL,
                        phase_offset: PhaseOffset::ZERO,
                        polarity: LfoPolarity::Bipolar,
                        tempo_sync: None,
                        seed: None,
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(2),
                    IrNodeKind::SampleHold {
                        settings: SampleHoldSettings {
                            source: SampleHoldSource::Noise,
                            mode,
                            slew: Milliseconds::ZERO,
                            seed: VoiceNoiseSeed::new(seed),
                        },
                    },
                    ExecutionScope::Global,
                )
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(2), PortId::new(1)),
                    SignalDomain::Control,
                ),
            NodeId::new(2),
        );
        render_control(&ir, 48_000.0, 4_800)
    };

    let a = run_noise(7, SampleHoldMode::SampleAndHold);
    let b = run_noise(7, SampleHoldMode::SampleAndHold);
    let c = run_noise(8, SampleHoldMode::SampleAndHold);
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(a.iter().any(|&v| v.abs() > 0.05));
    // Sample & Hold stays constant between triggers (check adjacent samples after first trigger).
    let flat_runs = a.windows(2).filter(|w| w[0] == w[1] && w[0] != 0.0).count();
    assert!(
        flat_runs > 1000,
        "S&H must hold steady between triggers: {flat_runs}"
    );
}

#[test]
fn clock_divider_divides_counts_and_respects_phase() {
    // 100 Hz square clock -> 10 pulses in 0.1 s (4800 samples).
    // With factor=4, phase=0 -> fires on edges 0, 4, 8 (3 rising edges).
    // With factor=4, phase=2 -> fires on edges 2, 6 (2 rising edges).
    let run = |factor: u8, phase: u8| {
        let ir = tap_control(
            GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::Lfo {
                        restart_on_assignment: false,
                        waveform: LfoWaveform::Square,
                        rate: Hertz::new(100.0).unwrap(),
                        depth: NormalizedValue::FULL,
                        phase_offset: PhaseOffset::ZERO,
                        polarity: LfoPolarity::Bipolar,
                        tempo_sync: None,
                        seed: None,
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(2),
                    IrNodeKind::ClockDivider {
                        settings: ClockDividerSettings {
                            factor: StepCount::new(factor),
                            phase: StepCount::new(phase),
                            pulse_width: NormalizedValue::new(0.25).unwrap(),
                        },
                    },
                    ExecutionScope::Global,
                )
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(2), PortId::FIRST),
                    SignalDomain::Control,
                ),
            NodeId::new(2),
        );
        render_control(&ir, 48_000.0, 4_800)
    };

    let rising_edges = |samples: &[f32]| -> Vec<usize> {
        let mut edges = Vec::new();
        let mut prev = false;
        for (i, &s) in samples.iter().enumerate() {
            let high = s > 0.5;
            if high && !prev {
                edges.push(i);
            }
            prev = high;
        }
        edges
    };

    let e0 = rising_edges(&run(4, 0));
    let e2 = rising_edges(&run(4, 2));
    assert_eq!(e0.len(), 3, "factor 4 phase 0 edges: {e0:?}");
    assert_eq!(e2.len(), 2, "factor 4 phase 2 edges: {e2:?}");
    assert!(
        e2[0] > e0[0] && e2[0] < e0[1],
        "phase 2 should land halfway between phase 0 edges"
    );
}

#[test]
fn attenuverter_scales_inverts_offsets_and_clamps() {
    let run = |scale: f32, offset: f32, clamp: bool| {
        let ir = tap_control(
            GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::ControlConstant {
                        value: NormalizedValue::new(0.75).unwrap(),
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(2),
                    IrNodeKind::Attenuverter {
                        settings: AttenuverterSettings {
                            scale: Gain::new(scale).unwrap(),
                            offset: BipolarValue::new(offset).unwrap(),
                            clamp,
                        },
                    },
                    ExecutionScope::Global,
                )
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(2), PortId::FIRST),
                    SignalDomain::Control,
                ),
            NodeId::new(2),
        );
        render_control(&ir, 48_000.0, 128)[64]
    };

    // 0.75 * -2.0 + 0.25 = -1.25 (unclamped) vs -1.0 (clamped)
    assert!((run(-2.0, 0.25, false) - (-1.25)).abs() < 1e-5);
    assert!((run(-2.0, 0.25, true) - (-1.0)).abs() < 1e-5);
    // Tiny subnormal output flushes cleanly to exact 0.0.
    let subnormal_ir = tap_control(
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(1e-35).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Attenuverter {
                    settings: AttenuverterSettings {
                        scale: Gain::new(1e-6).unwrap(),
                        offset: BipolarValue::ZERO,
                        clamp: false,
                    },
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Control,
            ),
        NodeId::new(2),
    );
    let sub = render_control(&subnormal_ir, 48_000.0, 128);
    assert!(
        sub.iter().all(|&v| v == 0.0),
        "subnormal output was not flushed"
    );
}

#[test]
fn slew_limiter_falling_link_and_cv_modulation() {
    // 25 Hz square wave alternates +1 and -1 every 20 ms (960 samples at 48 kHz).
    let run = |rise: f32, fall: f32, link: bool, rise_cv: Option<f32>| {
        let mut b = GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Square,
                    rate: Hertz::new(25.0).unwrap(),
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::SlewLimiter {
                    settings: SlewLimiterSettings {
                        rise: Milliseconds::new(rise).unwrap(),
                        fall: Milliseconds::new(fall).unwrap(),
                        link,
                        shape: SlewShape::Linear,
                    },
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Control,
            );
        if let Some(cv) = rise_cv {
            b = b
                .node(
                    NodeId::new(3),
                    IrNodeKind::ControlConstant {
                        value: NormalizedValue::new(cv).unwrap(),
                    },
                    ExecutionScope::Global,
                )
                .connect(
                    (NodeId::new(3), PortId::FIRST),
                    (NodeId::new(2), PortId::new(1)),
                    SignalDomain::Control,
                );
        }
        render_control(&tap_control(b, NodeId::new(2)), 48_000.0, 2_400)
    };

    // Unlinked: fast 5 ms rise, slow 100 ms fall -> at sample 1440 (10 ms into -1 phase),
    // output has barely fallen (~+0.9).
    let unlinked = run(5.0, 100.0, false, None);
    // Linked: fall uses rise (5 ms) -> falls 2.0 units in 10 ms -> already at -1.0!
    let linked = run(5.0, 100.0, true, None);
    assert!(
        unlinked[1440] > 0.7,
        "unlinked slow fall: {}",
        unlinked[1440]
    );
    assert!(linked[1440] < -0.9, "linked fast fall: {}", linked[1440]);

    // Positive rise_cv (+1.0 -> 4x slower rise) slows upward ramp dramatically.
    let slow_cv = run(5.0, 100.0, false, Some(1.0));
    assert!(
        unlinked[240] > slow_cv[240] + 0.4,
        "rise_cv should slow rise: base={} cv={}",
        unlinked[240],
        slow_cv[240]
    );
}

#[test]
fn sample_hold_track_and_hold_and_slew() {
    // 100 Hz sine sampled by a 20 Hz square gate in TrackAndHold mode: tracks while gate
    // is high, holds steady while gate is low.
    let run = |slew_ms: f32| {
        let ir = tap_control(
            GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::Lfo {
                        restart_on_assignment: false,
                        waveform: LfoWaveform::Sine,
                        rate: Hertz::new(100.0).unwrap(),
                        depth: NormalizedValue::FULL,
                        phase_offset: PhaseOffset::ZERO,
                        polarity: LfoPolarity::Bipolar,
                        tempo_sync: None,
                        seed: None,
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(2),
                    IrNodeKind::Lfo {
                        restart_on_assignment: false,
                        waveform: LfoWaveform::Square,
                        rate: Hertz::new(20.0).unwrap(),
                        depth: NormalizedValue::FULL,
                        phase_offset: PhaseOffset::ZERO,
                        polarity: LfoPolarity::Bipolar,
                        tempo_sync: None,
                        seed: None,
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(3),
                    IrNodeKind::SampleHold {
                        settings: SampleHoldSettings {
                            source: SampleHoldSource::Input,
                            mode: SampleHoldMode::TrackAndHold,
                            slew: Milliseconds::new(slew_ms).unwrap(),
                            seed: VoiceNoiseSeed::new(7),
                        },
                    },
                    ExecutionScope::Global,
                )
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(3), PortId::FIRST),
                    SignalDomain::Control,
                )
                .connect(
                    (NodeId::new(2), PortId::FIRST),
                    (NodeId::new(3), PortId::new(1)),
                    SignalDomain::Control,
                ),
            NodeId::new(3),
        );
        render_control(&ir, 48_000.0, 4_800)
    };

    let raw = run(0.0);
    // During first half-cycle of 20 Hz square (samples 0..1200), gate is high -> tracks sine.
    let moving_high = raw[100..1100]
        .windows(2)
        .filter(|w| (w[0] - w[1]).abs() > 1e-4)
        .count();
    assert!(
        moving_high > 800,
        "T&H must track while gate high: {moving_high}"
    );
    // During low half-cycle (samples 1300..2300), gate is low -> holds constant.
    let flat_low = raw[1300..2300].windows(2).filter(|w| w[0] == w[1]).count();
    assert!(flat_low > 990, "T&H must hold while gate low: {flat_low}");

    // Enabling output slew smooths transitions compared to raw stepped tracking.
    let slewed = run(20.0);
    let diff: f32 = raw
        .iter()
        .zip(&slewed)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(diff > 0.1, "slew should visibly smooth output: {diff}");
}

#[test]
fn clock_divider_fast_clock_high_pulse_width_and_external_reset() {
    let rising_edges = |samples: &[f32]| -> Vec<usize> {
        let mut edges = Vec::new();
        let mut prev = false;
        for (i, &s) in samples.iter().enumerate() {
            let high = s > 0.5;
            if high && !prev {
                edges.push(i);
            }
            prev = high;
        }
        edges
    };

    // 1. 200 Hz clock, factor=1, 50% width over 0.05 s (2400 samples) -> 10 edges (initial
    //    pulse must NOT overlap edge 2!).
    let fast_ir = tap_control(
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Square,
                    rate: Hertz::new(200.0).unwrap(),
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::ClockDivider {
                    settings: ClockDividerSettings {
                        factor: StepCount::new(1),
                        phase: StepCount::new(0),
                        pulse_width: NormalizedValue::new(0.5).unwrap(),
                    },
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Control,
            ),
        NodeId::new(2),
    );
    let fast_edges = rising_edges(&render_control(&fast_ir, 48_000.0, 2_400));
    assert_eq!(
        fast_edges.len(),
        10,
        "200 Hz factor=1 lost edges: {fast_edges:?}"
    );

    // 2. 2 kHz clock, factor=1, 99% width over 0.01 s (480 samples) -> 20 edges (at least
    //    one low sample reserved between consecutive pulses!).
    let high_pw_ir = tap_control(
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Square,
                    rate: Hertz::new(2_000.0).unwrap(),
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::ClockDivider {
                    settings: ClockDividerSettings {
                        factor: StepCount::new(1),
                        phase: StepCount::new(0),
                        pulse_width: NormalizedValue::new(0.99).unwrap(),
                    },
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Control,
            ),
        NodeId::new(2),
    );
    let pw_edges = rising_edges(&render_control(&high_pw_ir, 48_000.0, 480));
    assert_eq!(
        pw_edges.len(),
        20,
        "2 kHz 99% PW merged edges: {pw_edges:?}"
    );

    // 3. External reset at 50 Hz on a 100 Hz clock with factor=4 resets every 2 clock edges,
    //    so phase=0 fires on EVERY 2nd clock edge instead of every 4th (5 edges in 0.1 s!).
    let reset_ir = tap_control(
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Square,
                    rate: Hertz::new(100.0).unwrap(),
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Square,
                    rate: Hertz::new(50.0).unwrap(),
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(3),
                IrNodeKind::ClockDivider {
                    settings: ClockDividerSettings {
                        factor: StepCount::new(4),
                        phase: StepCount::new(0),
                        pulse_width: NormalizedValue::new(0.25).unwrap(),
                    },
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Control,
            )
            .connect(
                (NodeId::new(2), PortId::FIRST),
                (NodeId::new(3), PortId::new(1)),
                SignalDomain::Control,
            ),
        NodeId::new(3),
    );
    let reset_edges = rising_edges(&render_control(&reset_ir, 48_000.0, 4_800));
    assert_eq!(
        reset_edges.len(),
        5,
        "external reset should re-sync count: {reset_edges:?}"
    );
}
