//! Stage 2A integration tests: 6-band TPT SVF EQ, upgraded Compressor (pre-rectification
//! L/R HPF, soft knee, Peak/RMS, GR observation tap), AudioUtility, and NoiseGate.

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::inserts::{
    AudioUtilitySettings, ChannelMode, CompressorDetector, CompressorSettings, EqBandSettings,
    EqSettings, EqShape, NoiseGateSettings,
};
use perty_engine::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use perty_engine::node::{GAIN_REDUCTION_OUT, TapData};
use perty_engine::observe::ObservationSubscriptions;
use perty_engine::offline::render_offline;
use perty_engine::plan::VoiceInstanceIndex;
use perty_engine::profile::HostProfile;
use perty_engine::publish::PublicationArbiter;
use perty_engine::quantities::{
    Amplitude, ChannelLayout, Decibels, Hertz, Milliseconds, NormalizedValue, Ratio, Resonance,
    SampleRate,
};
use perty_engine::render::AudioBlockMut;
use perty_engine::schedule::{AdmittedCompiledStream, CompiledEventScheduler};
use perty_engine::stream::StreamControl;
use perty_engine::time::{FrameCount, PlanPosition, SampleTime, StreamAnchor};

fn harness_profile(rate_hz: f32) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(rate_hz).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}

fn render_stereo(ir: &GraphIr, rate_hz: f32, frames: u64) -> Vec<f32> {
    let config = RenderConfig::new(harness_profile(rate_hz));
    let plan = compile(ir, &config).into_plan().unwrap();
    render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &[]).unwrap()
}

fn render_and_measure_gr(ir: &GraphIr, tap_node: NodeId, quanta: usize) -> (f32, f32) {
    let profile = harness_profile(48_000.0);
    let config = RenderConfig::new(profile);
    let plan = compile(ir, &config).into_plan().unwrap();
    let slot = plan
        .resolve_tap_instance(tap_node, GAIN_REDUCTION_OUT, VoiceInstanceIndex::FIRST)
        .expect("dynamics node declares GR tap");
    let meta = plan.tap_metadata(slot).unwrap();
    assert_eq!(meta.data, TapData::GainReduction);
    assert_eq!(meta.layout, ChannelLayout::Mono);
    let mut store = ObservationSubscriptions::prepare(&profile, &plan).unwrap();
    let sub = store.subscribe(&plan, slot).unwrap();
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile).unwrap();
    let admitted = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let mut sched = CompiledEventScheduler::prepare(&mut control, &admitted).unwrap();
    let mut audio = [0.0_f32; 128];
    let mut gr_buf = [0.0_f32; 64];
    let mut last_gr = 0.0_f32;
    let mut last_audio_l = 0.0_f32;
    let mut total_gr_frames = 0_u64;
    for _ in 0..quanta {
        let block = AudioBlockMut::new(&mut audio, 64, ChannelLayout::Stereo).unwrap();
        sched
            .render_observed(&mut renderer, &mut arbiter, None, Some(&mut store), block)
            .unwrap();
        let read = store.read(sub, &mut gr_buf).unwrap();
        if let Some(n) = read.frames.as_usize()
            && n > 0
        {
            total_gr_frames += n as u64;
            last_gr = gr_buf[n - 1];
        }
        last_audio_l = audio[126];
    }
    assert!(total_gr_frames > 0, "GR tap must produce frames");
    (last_audio_l, last_gr)
}

#[test]
fn eq_six_band_cuts_boosts_and_stays_stable_at_20hz_192khz() {
    let mut settings = EqSettings::default();
    settings.bands[0] = EqBandSettings {
        enabled: true,
        shape: EqShape::LowCut24,
        frequency: Hertz::new(20.0).unwrap(),
        gain: Decibels::ZERO,
        q: Resonance::BUTTERWORTH,
    };
    settings.bands[2] = EqBandSettings {
        enabled: true,
        shape: EqShape::Bell,
        frequency: Hertz::new(1000.0).unwrap(),
        gain: Decibels::new(6.0).unwrap(),
        q: Resonance::new(1.5).unwrap(),
    };
    settings.output_trim = Decibels::new(-3.0).unwrap();

    let ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Sine {
                frequency: Hertz::new(1000.0).unwrap(),
                amplitude: Amplitude::new(0.25).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Eq { settings },
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();

    let out = render_stereo(&ir, 192_000.0, 12_800);
    assert!(out.iter().all(|s| s.is_finite()));
    // Steady-state peak at 1000 Hz should be +6 dB - 3 dB = +3 dB above 0.25 (~0.353).
    let tail_peak = out[out.len() / 2..]
        .iter()
        .fold(0.0_f32, |a, b| a.max(b.abs()));
    let expected = 0.25 * 10.0_f32.powf(3.0 / 20.0);
    assert!(
        (tail_peak - expected).abs() < 0.015,
        "peak {tail_peak} vs expected {expected}"
    );
}

#[test]
fn compressor_soft_knee_rms_internal_hpf_and_gr_tap() {
    let build_comp = |freq: f32, hpf: f32, knee: f32, detector: CompressorDetector| {
        let settings = CompressorSettings {
            threshold: Decibels::new(-18.0).unwrap(),
            ratio: Ratio::new(8.0).unwrap(),
            knee: Decibels::new(knee).unwrap(),
            detector,
            attack: Milliseconds::new(1.0).unwrap(),
            release: Milliseconds::new(50.0).unwrap(),
            makeup: Decibels::ZERO,
            mix: NormalizedValue::FULL,
            sidechain_enabled: false,
            sidechain_filter: Hertz::new(hpf).unwrap(),
        };
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Sine {
                    frequency: Hertz::new(freq).unwrap(),
                    amplitude: Amplitude::new(0.5).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Compressor { settings },
                ExecutionScope::Global,
            )
            .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(2), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap()
    };

    // 1. Internal detector HPF attenuates low-frequency triggering (50 Hz sine vs 400 Hz HPF).
    let (_, gr_no_hpf) = render_and_measure_gr(
        &build_comp(50.0, 20.0, 0.0, CompressorDetector::Peak),
        NodeId::new(2),
        80,
    );
    let (_, gr_with_hpf) = render_and_measure_gr(
        &build_comp(50.0, 400.0, 0.0, CompressorDetector::Peak),
        NodeId::new(2),
        80,
    );
    assert!(
        gr_no_hpf > gr_with_hpf + 5.0,
        "internal detector HPF should reduce 50 Hz triggering: no_hpf={gr_no_hpf} vs hpf={gr_with_hpf}"
    );

    // 2. RMS detector reads ~3 dB lower on a sine wave than Peak detector, so less GR.
    let (_, gr_peak) = render_and_measure_gr(
        &build_comp(1000.0, 20.0, 0.0, CompressorDetector::Peak),
        NodeId::new(2),
        80,
    );
    let (_, gr_rms) = render_and_measure_gr(
        &build_comp(1000.0, 20.0, 0.0, CompressorDetector::Rms),
        NodeId::new(2),
        80,
    );
    assert!(
        gr_peak > gr_rms + 1.5,
        "Peak GR ({gr_peak}) should exceed RMS GR ({gr_rms}) on a sine wave"
    );

    // 3. Soft knee begins compressing smoothly below threshold (-20 dBFS inside [-24, -12] knee).
    let soft_ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::new(0.1).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Compressor {
                settings: CompressorSettings {
                    threshold: Decibels::new(-18.0).unwrap(),
                    ratio: Ratio::new(8.0).unwrap(),
                    knee: Decibels::new(12.0).unwrap(),
                    detector: CompressorDetector::Peak,
                    attack: Milliseconds::new(1.0).unwrap(),
                    release: Milliseconds::new(50.0).unwrap(),
                    makeup: Decibels::ZERO,
                    mix: NormalizedValue::FULL,
                    sidechain_enabled: false,
                    sidechain_filter: Hertz::new(20.0).unwrap(),
                },
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let (_, soft_gr) = render_and_measure_gr(&soft_ir, NodeId::new(2), 80);
    assert!(
        soft_gr > 0.3 && soft_gr < 3.0,
        "soft knee at -20 dBFS (threshold -18 dB, knee 12 dB) should gently compress: {soft_gr} dB"
    );
}

#[test]
fn audio_utility_modes_polarity_swap_gain_and_dc_block() {
    let run_util =
        |settings: AudioUtilitySettings, amp: f32, pan: f32, frames: u64| -> (f32, f32) {
            let ir = GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::Constant {
                        level: Amplitude::new(amp).unwrap(),
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(2),
                    IrNodeKind::Balance {
                        level: Amplitude::UNITY,
                        pan: perty_engine::controller::BipolarValue::new(pan).unwrap(),
                        muted: false,
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(3),
                    IrNodeKind::AudioUtility { settings },
                    ExecutionScope::Global,
                )
                .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(2), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (NodeId::new(2), PortId::FIRST),
                    (NodeId::new(3), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (NodeId::new(3), PortId::FIRST),
                    (NodeId::new(4), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .unwrap();
            let out = render_stereo(&ir, 48_000.0, frames);
            (out[out.len() - 2], out[out.len() - 1])
        };

    // Hard-left panned signal (L > 0, R = 0) swapped -> (0, L) with +6.02 dB (~2x)
    let (base_l, base_r) = run_util(AudioUtilitySettings::default(), 0.5, -1.0, 128);
    assert!(base_l > 0.3 && base_r.abs() < 1e-4);

    let (l, r) = run_util(
        AudioUtilitySettings {
            gain: Decibels::new(6.0206).unwrap(),
            swap_lr: true,
            ..Default::default()
        },
        0.5,
        -1.0,
        128,
    );
    assert!(
        l.abs() < 1e-4 && (r - base_l * 2.0).abs() < 0.01,
        "swap+gain: ({l}, {r}) vs base_l={base_l}"
    );

    // Mono sum of (base_l, 0) -> (base_l/2, base_l/2), invert left -> (-base_l/2, base_l/2)
    let (l, r) = run_util(
        AudioUtilitySettings {
            channel_mode: ChannelMode::Mono,
            invert_left: true,
            ..Default::default()
        },
        0.5,
        -1.0,
        128,
    );
    assert!(
        (l - (-base_l * 0.5)).abs() < 0.01 && (r - base_l * 0.5).abs() < 0.01,
        "mono+invL: ({l}, {r})"
    );

    // DC blocker removes constant DC offset after settling
    let (l, r) = run_util(
        AudioUtilitySettings {
            dc_block: true,
            ..Default::default()
        },
        0.5,
        0.0,
        25_600,
    );
    assert!(
        l.abs() < 0.01 && r.abs() < 0.01,
        "dc_block should remove DC: ({l}, {r})"
    );
}

#[test]
fn noise_gate_hysteresis_hold_range_sidechain_and_gr_tap() {
    let run_gate =
        |main_amp: f32, side_amp: Option<f32>, settings: NoiseGateSettings| -> (f32, f32) {
            let mut b = GraphIr::builder()
                .node(
                    NodeId::new(1),
                    IrNodeKind::Constant {
                        level: Amplitude::new(main_amp).unwrap(),
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(3),
                    IrNodeKind::NoiseGate { settings },
                    ExecutionScope::Global,
                )
                .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NodeId::new(1), PortId::FIRST),
                    (NodeId::new(3), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (NodeId::new(3), PortId::FIRST),
                    (NodeId::new(4), PortId::FIRST),
                    SignalDomain::Audio,
                );
            if let Some(side) = side_amp {
                b = b
                    .node(
                        NodeId::new(2),
                        IrNodeKind::Constant {
                            level: Amplitude::new(side).unwrap(),
                        },
                        ExecutionScope::Global,
                    )
                    .connect(
                        (NodeId::new(2), PortId::FIRST),
                        (NodeId::new(3), PortId::new(1)),
                        SignalDomain::Audio,
                    );
            }
            let ir = b.build().unwrap();
            render_and_measure_gr(&ir, NodeId::new(3), 40)
        };

    let settings = NoiseGateSettings {
        threshold: Decibels::new(-20.0).unwrap(),
        range: Decibels::new(40.0).unwrap(),
        attack: Milliseconds::new(1.0).unwrap(),
        hold: Milliseconds::new(10.0).unwrap(),
        release: Milliseconds::new(20.0).unwrap(),
        hysteresis: Decibels::new(4.0).unwrap(),
        sidechain_enabled: false,
    };

    // Quiet signal (-40 dBFS = 0.01) stays gated by 40 dB (GR ~ 40 dB).
    let (out_closed, gr_closed) = run_gate(0.01, None, settings);
    assert!(
        gr_closed > 38.0 && out_closed < 0.0005,
        "closed gate: out={out_closed}, gr={gr_closed}"
    );

    // Loud signal (-6 dBFS = 0.5) opens gate cleanly (GR ~ 0 dB).
    let (out_open, gr_open) = run_gate(0.5, None, settings);
    assert!(
        gr_open < 0.1 && (out_open - 0.5).abs() < 0.01,
        "open gate: out={out_open}, gr={gr_open}"
    );

    // External sidechain opens gate for quiet main signal when sidechain is loud.
    let sc_settings = NoiseGateSettings {
        sidechain_enabled: true,
        ..settings
    };
    let (out_sc, gr_sc) = run_gate(0.01, Some(0.5), sc_settings);
    assert!(
        gr_sc < 0.1 && (out_sc - 0.01).abs() < 0.001,
        "sidechain-keyed open gate: out={out_sc}, gr={gr_sc}"
    );
}
