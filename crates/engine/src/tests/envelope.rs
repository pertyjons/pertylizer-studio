//! ADR-0105 tests for envelope curve shaping (`attack_curve`, `decay_curve`, `release_curve`)
//! and `time_scale`.

use crate::compile::{RenderConfig, compile};
use crate::controller::BipolarValue;
use crate::diagnostics::{CompileError, PreparationFault};
use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use crate::node::kernels::{
    ENVELOPE_GATE, InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, Segment, TimedControl,
    envelope,
};
use crate::profile::HostProfile;
use crate::quantities::{
    Amplitude, ChannelLayout, NormalizedValue, ParameterValue, SampleRate, Seconds, SegmentFrames,
};
use crate::time::{FrameCount, QUANTUM_FRAMES, QuantumOffset, QuantumTimeline};
use crate::voice::{EnvelopeShaping, EnvelopeTimeScale};

const RATE: f64 = 48_000.0;

fn secs(frames: u32) -> Seconds {
    Seconds::new(frames as f32 / RATE as f32).expect("finite non-negative seconds")
}

fn bipolar(v: f32) -> BipolarValue {
    BipolarValue::new(v).expect("curve in [-1, 1]")
}

fn scale(v: f32) -> EnvelopeTimeScale {
    EnvelopeTimeScale::new(v).expect("positive finite time scale")
}

fn prepared_env(
    attack_frames: u32,
    decay_frames: u32,
    sustain: f32,
    release_frames: u32,
    shaping: EnvelopeShaping,
) -> PreparedNode {
    PreparedNode::Envelope {
        attack: secs(attack_frames),
        decay: secs(decay_frames),
        release: secs(release_frames),
        sustain: NormalizedValue::new(sustain).expect("sustain in [0, 1]"),
        velocity_sensitivity: NormalizedValue::FULL,
        shaping,
        rate: RATE,
    }
}

fn gate_at(offset: u16, held: bool) -> TimedControl {
    TimedControl::parameter(
        QuantumOffset::new(offset).expect("offset inside quantum"),
        ENVELOPE_GATE,
        ParameterValue::new(if held { 1.0 } else { 0.0 }).expect("finite"),
    )
}

fn run_block(
    prepared: &PreparedNode,
    state: &mut NodeState,
    frames: usize,
    controls: &[TimedControl],
    ramps: &[f32],
) -> Vec<f32> {
    let mut out = vec![0.0_f32; frames];
    let default_ramps = [1.0_f32; QUANTUM_FRAMES as usize];
    let ramps_slice = if ramps.is_empty() {
        &default_ramps[..]
    } else {
        ramps
    };
    let mut io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out,
        channels: ChannelLayout::Mono,
        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
        timeline: QuantumTimeline::linear(None),
        controls,
        ramps: ramps_slice,
        samples: &[],
        scripts: crate::script::ScriptResources::default(),
        history: &mut [],
    };
    envelope(prepared, state, &mut io);
    out
}

fn pack_ramps(slots: [[f32; QUANTUM_FRAMES as usize]; 5]) -> Vec<f32> {
    let mut flat = Vec::with_capacity(5 * QUANTUM_FRAMES as usize);
    for slot in slots {
        flat.extend_from_slice(&slot);
    }
    flat
}

#[test]
fn linear_shaping_matches_adr_0042_bit_for_bit() {
    let prepared = prepared_env(64, 48, 0.4, 32, EnvelopeShaping::LINEAR);
    let mut state = NodeState::initial(&prepared);

    // Attack (64) + Decay (48) + Sustain (16) = 128 frames (rendered in 64-frame quanta).
    let mut held = run_block(&prepared, &mut state, 64, &[gate_at(0, true)], &[]);
    held.extend(run_block(&prepared, &mut state, 64, &[], &[]));
    // Exact ADR-0042 attack: target = 1.0, step = (0.0 - 1.0) / 64.0.
    let attack_step = (0.0_f32 - 1.0_f32) / 64.0_f32;
    for (i, &sample) in held[..64].iter().enumerate() {
        let remaining = (64 - i) as f32;
        let expected = 1.0_f32 + remaining * attack_step;
        assert_eq!(
            sample.to_bits(),
            expected.to_bits(),
            "linear attack frame {i} drifted from ADR-0042"
        );
    }
    // Exact ADR-0042 decay: target = 0.4, step = (1.0 - 0.4) / 48.0.
    let decay_step = (1.0_f32 - 0.4_f32) / 48.0_f32;
    for (i, &sample) in held[64..112].iter().enumerate() {
        let remaining = (48 - i) as f32;
        let expected = 0.4_f32 + remaining * decay_step;
        assert_eq!(
            sample.to_bits(),
            expected.to_bits(),
            "linear decay frame {i} drifted from ADR-0042"
        );
    }
    for (i, &sample) in held[112..128].iter().enumerate() {
        assert_eq!(sample.to_bits(), 0.4_f32.to_bits(), "sustain frame {i}");
    }

    // Release (32) + Idle (8).
    let rel = run_block(&prepared, &mut state, 40, &[gate_at(0, false)], &[]);
    let rel_step = (0.4_f32 - 0.0_f32) / 32.0_f32;
    for (i, &sample) in rel[..32].iter().enumerate() {
        let remaining = (32 - i) as f32;
        let expected = 0.0_f32 + remaining * rel_step;
        assert_eq!(
            sample.to_bits(),
            expected.to_bits(),
            "linear release frame {i} drifted from ADR-0042"
        );
    }
    for &sample in &rel[32..] {
        assert_eq!(sample.to_bits(), 0.0_f32.to_bits());
    }
}

#[test]
fn attack_curve_shapes_progress_and_preserves_exact_frame_count() {
    for c in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
        let shaping = EnvelopeShaping {
            attack_curve: bipolar(c),
            ..EnvelopeShaping::LINEAR
        };
        let prepared = prepared_env(64, 16, 0.5, 16, shaping);
        let mut state = NodeState::initial(&prepared);
        let mut out = run_block(&prepared, &mut state, 64, &[gate_at(0, true)], &[]);
        out.extend(run_block(&prepared, &mut state, 1, &[], &[]));

        assert_eq!(out[0], 0.0, "attack must start at exact 0.0 for curve {c}");
        assert!(
            (out[64] - 1.0).abs() < 1e-6,
            "64-frame attack must arrive at 1.0 on frame 64 for curve {c}, got {}",
            out[64]
        );
        assert!(
            out[..=64].windows(2).all(|w| w[1] >= w[0]),
            "attack must be monotonic for curve {c}"
        );

        let mid = out[32];
        let expected_mid = if c > 0.0 {
            0.5_f32.powf(1.0 + 4.0 * c)
        } else if c < 0.0 {
            1.0 - 0.5_f32.powf(1.0 + 4.0 * (-c))
        } else {
            0.5
        };
        assert!(
            (mid - expected_mid).abs() < 1e-6,
            "attack midpoint for curve {c}: got {mid}, expected {expected_mid}"
        );
        if c > 0.0 {
            assert!(mid < 0.5, "positive curve {c} must be convex (slow start)");
        } else if c < 0.0 {
            assert!(mid > 0.5, "negative curve {c} must be concave (fast start)");
        }
    }
}

#[test]
fn decay_curve_shapes_progress_from_peak_to_sustain() {
    for c in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
        let shaping = EnvelopeShaping {
            decay_curve: bipolar(c),
            ..EnvelopeShaping::LINEAR
        };
        // Zero-frame attack -> frame 0 is start of 64-frame decay from 1.0 to 0.25.
        let prepared = prepared_env(0, 64, 0.25, 16, shaping);
        let mut state = NodeState::initial(&prepared);
        let mut out = run_block(&prepared, &mut state, 64, &[gate_at(0, true)], &[]);
        out.extend(run_block(&prepared, &mut state, 1, &[], &[]));

        assert_eq!(out[0], 1.0, "decay must start at exact 1.0 for curve {c}");
        assert!(
            (out[64] - 0.25).abs() < 1e-6,
            "64-frame decay must settle at sustain 0.25 on frame 64 for curve {c}, got {}",
            out[64]
        );
        assert!(
            out[..=64].windows(2).all(|w| w[1] <= w[0]),
            "decay must fall monotonically for curve {c}"
        );

        let p_mid = if c > 0.0 {
            0.5_f32.powf(1.0 + 4.0 * c)
        } else if c < 0.0 {
            1.0 - 0.5_f32.powf(1.0 + 4.0 * (-c))
        } else {
            0.5
        };
        let expected_mid = 1.0 + (0.25 - 1.0) * p_mid;
        assert!(
            (out[32] - expected_mid).abs() < 1e-6,
            "decay midpoint for curve {c}: got {}, expected {expected_mid}",
            out[32]
        );
    }
}

#[test]
fn release_curve_shapes_progress_to_silence() {
    for c in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
        let shaping = EnvelopeShaping {
            release_curve: bipolar(c),
            ..EnvelopeShaping::LINEAR
        };
        let prepared = prepared_env(0, 0, 0.8, 64, shaping);
        let mut state = NodeState::initial(&prepared);
        let _ = run_block(&prepared, &mut state, 8, &[gate_at(0, true)], &[]);
        let mut out = run_block(&prepared, &mut state, 64, &[gate_at(0, false)], &[]);
        out.extend(run_block(&prepared, &mut state, 1, &[], &[]));

        assert_eq!(
            out[0], 0.8,
            "release must start at sustain 0.8 for curve {c}"
        );
        assert_eq!(
            out[64], 0.0,
            "64-frame release must reach exact 0.0 on frame 64 for curve {c}"
        );
        assert!(
            matches!(
                state,
                NodeState::Envelope {
                    segment: Segment::Idle,
                    ..
                }
            ),
            "envelope must be Idle after release completes for curve {c}"
        );
        assert!(
            out[..=64].windows(2).all(|w| w[1] <= w[0]),
            "release must fall monotonically for curve {c}"
        );

        let p_mid = if c > 0.0 {
            0.5_f32.powf(1.0 + 4.0 * c)
        } else if c < 0.0 {
            1.0 - 0.5_f32.powf(1.0 + 4.0 * (-c))
        } else {
            0.5
        };
        let expected_mid = 0.8 * (1.0 - p_mid);
        assert!(
            (out[32] - expected_mid).abs() < 1e-6,
            "release midpoint for curve {c}: got {}, expected {expected_mid}",
            out[32]
        );
    }
}

#[test]
fn mid_segment_release_retrigger_and_partition_invariance_under_curves() {
    let shaping = EnvelopeShaping {
        time_scale: EnvelopeTimeScale::UNITY,
        attack_curve: bipolar(0.75),
        decay_curve: bipolar(-0.5),
        release_curve: bipolar(-0.6),
    };
    let prepared = prepared_env(64, 48, 0.5, 64, shaping);

    let events = [(0_usize, true), (23, false), (45, true), (192, false)];
    let render_partitioned = |block: usize| {
        let mut state = NodeState::initial(&prepared);
        let mut out = Vec::with_capacity(256);
        for start in (0..256).step_by(block) {
            let mut block_controls = Vec::new();
            for &(pos, held) in &events {
                if (start..start + block).contains(&pos) {
                    block_controls.push(gate_at((pos - start) as u16, held));
                }
            }
            out.extend(run_block(
                &prepared,
                &mut state,
                block,
                &block_controls,
                &[],
            ));
        }
        out
    };

    let by_64 = render_partitioned(64);
    let by_16 = render_partitioned(16);

    // Continuity at gate-off mid-attack (frame 23) and retrigger mid-release (frame 45):
    let expected_at_23 = EnvelopeShaping::shape_progress(23.0 / 64.0, 0.75);
    assert!(
        (by_64[23] - expected_at_23).abs() < 1e-6,
        "mid-attack release started at {} instead of continuous level {expected_at_23}",
        by_64[23]
    );
    let expected_at_45 =
        expected_at_23 * (1.0 - EnvelopeShaping::shape_progress(22.0 / 64.0, -0.6));
    assert!(
        (by_64[45] - expected_at_45).abs() < 1e-6,
        "mid-release retrigger started at {} instead of continuous level {expected_at_45}",
        by_64[45]
    );
    // 64 frames after retrigger at 45 -> peak 1.0 at frame 109.
    assert!(
        (by_64[109] - 1.0).abs() < 1e-6,
        "retriggered attack must reach 1.0 at frame 109, got {}",
        by_64[109]
    );
    // 48 frames of decay after 109 -> sustain 0.5 at frame 157.
    assert!(
        (by_64[157] - 0.5).abs() < 1e-6,
        "decay after retrigger must reach 0.5 at frame 157, got {}",
        by_64[157]
    );

    // Partition invariance across 64-frame vs 16-frame blocks (bit-for-bit identical).
    for (i, (a, b)) in by_64.iter().zip(by_16.iter()).enumerate() {
        assert_eq!(
            a.to_bits(),
            b.to_bits(),
            "curved envelope partition drift at frame {i}: by_64={a} by_16={b}"
        );
    }
}

#[test]
fn time_scale_scales_authored_and_modulated_segment_durations() {
    let half = EnvelopeShaping {
        time_scale: scale(0.5),
        ..EnvelopeShaping::LINEAR
    };
    let double = EnvelopeShaping {
        time_scale: scale(2.0),
        ..EnvelopeShaping::LINEAR
    };

    // Base attack=64, decay=32, release=32.
    let p_half = prepared_env(64, 32, 0.5, 32, half);
    let mut s_half = NodeState::initial(&p_half);
    let out_half = run_block(&p_half, &mut s_half, 64, &[gate_at(0, true)], &[]);
    // Attack takes 32 frames -> peak at frame 32; decay takes 16 frames -> sustain at frame 48.
    assert!(
        (out_half[32] - 1.0).abs() < 1e-6,
        "half time_scale peak at 32"
    );
    assert!(
        (out_half[48] - 0.5).abs() < 1e-6,
        "half time_scale sustain at 48"
    );

    let p_double = prepared_env(64, 32, 0.5, 32, double);
    let mut s_double = NodeState::initial(&p_double);
    let mut out_double = run_block(&p_double, &mut s_double, 64, &[gate_at(0, true)], &[]);
    for _ in 0..3 {
        out_double.extend(run_block(&p_double, &mut s_double, 64, &[], &[]));
    }
    // Attack takes 128 frames -> peak at frame 128; decay takes 64 frames -> sustain at frame 192.
    assert!(
        (out_double[128] - 1.0).abs() < 1e-6,
        "double time_scale peak at 128"
    );
    assert!(
        (out_double[192] - 0.5).abs() < 1e-6,
        "double time_scale sustain at 192"
    );

    // Modulated attack/decay slots: slot 1 carries 20 frames (in seconds), slot 2 carries 10 frames,
    // and time_scale = 2.0 multiplies them to 40 and 20 frames.
    let ramps = pack_ramps([
        [1.0_f32; QUANTUM_FRAMES as usize],
        [secs(20).as_f32(); QUANTUM_FRAMES as usize],
        [secs(10).as_f32(); QUANTUM_FRAMES as usize],
        [0.25_f32; QUANTUM_FRAMES as usize],
        [secs(10).as_f32(); QUANTUM_FRAMES as usize],
    ]);
    let mut s_mod = NodeState::initial(&p_double);
    let out_mod = run_block(&p_double, &mut s_mod, 64, &[gate_at(0, true)], &ramps);
    // Attack = 20 * 2 = 40 frames -> peak at 40; Decay = 10 * 2 = 20 frames -> sustain 0.25 at 60.
    assert!(
        (out_mod[40] - 1.0).abs() < 1e-6,
        "modulated attack scaled by time_scale must peak at 40, got {}",
        out_mod[40]
    );
    assert!(
        (out_mod[60] - 0.25).abs() < 1e-6,
        "modulated decay scaled by time_scale must reach sustain at 60, got {}",
        out_mod[60]
    );
}

#[test]
fn time_scale_validation_overflow_refusal_and_runtime_saturation() {
    for bad in [
        0.0_f32,
        -0.0,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        assert!(
            EnvelopeTimeScale::new(bad).is_err(),
            "EnvelopeTimeScale::new({bad}) must fail"
        );
    }

    // Preparation refusal when duration * time_scale * rate > u32::MAX.
    let build_graph = |ts: f32| {
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Voice,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Envelope {
                    attack: Seconds::new(50_000.0).expect("valid seconds"),
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: EnvelopeShaping {
                        time_scale: scale(ts),
                        ..EnvelopeShaping::LINEAR
                    },
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(3), IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(2), PortId::FIRST),
                (NodeId::new(3), PortId::new(1)),
                SignalDomain::Control,
            )
            .connect(
                (NodeId::new(3), PortId::FIRST),
                (NodeId::new(4), PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("valid graph")
    };
    let rate = SampleRate::new(48_000.0).expect("rate");
    let profile =
        HostProfile::harness(rate, FrameCount::new(512), ChannelLayout::Mono).expect("profile");
    let config = RenderConfig::new(profile);

    // 50_000 * 1.0 * 48_000 = 2.4e9 <= u32::MAX -> accepted.
    assert!(
        compile(&build_graph(1.0), &config).into_plan().is_ok(),
        "50_000 s at time_scale 1.0 fits in u32::MAX"
    );
    // 50_000 * 2.0 * 48_000 = 4.8e9 > u32::MAX -> refused with SegmentTooLong.
    let err = compile(&build_graph(2.0), &config)
        .into_plan()
        .expect_err("50_000 s at time_scale 2.0 must exceed u32::MAX");
    assert!(
        matches!(
            err,
            CompileError::NodeNotPreparable {
                fault: PreparationFault::SegmentTooLong {
                    limit: u32::MAX,
                    ..
                },
                ..
            }
        ),
        "expected SegmentTooLong, got {err:?}"
    );

    // Runtime saturation in kernel when modulated attack overflows or goes negative.
    let prepared = prepared_env(
        16,
        16,
        0.5,
        16,
        EnvelopeShaping {
            time_scale: scale(2.0),
            attack_curve: bipolar(0.5),
            ..EnvelopeShaping::LINEAR
        },
    );
    let ramps_overflow = pack_ramps([
        [1.0_f32; QUANTUM_FRAMES as usize],
        [1.0e9_f32; QUANTUM_FRAMES as usize],
        [0.0_f32; QUANTUM_FRAMES as usize],
        [0.5_f32; QUANTUM_FRAMES as usize],
        [0.0_f32; QUANTUM_FRAMES as usize],
    ]);
    let mut s_overflow = NodeState::initial(&prepared);
    let out_overflow = run_block(
        &prepared,
        &mut s_overflow,
        8,
        &[gate_at(0, true)],
        &ramps_overflow,
    );
    assert!(out_overflow.iter().all(|v| v.is_finite()));
    assert!(matches!(
        s_overflow,
        NodeState::Envelope {
            segment: Segment::Attack,
            total,
            ..
        } if total == SegmentFrames::new(u32::MAX)
    ));

    let ramps_neg = pack_ramps([
        [1.0_f32; QUANTUM_FRAMES as usize],
        [-5.0_f32; QUANTUM_FRAMES as usize],
        [0.0_f32; QUANTUM_FRAMES as usize],
        [0.5_f32; QUANTUM_FRAMES as usize],
        [0.0_f32; QUANTUM_FRAMES as usize],
    ]);
    let mut s_neg = NodeState::initial(&prepared);
    let out_neg = run_block(&prepared, &mut s_neg, 8, &[gate_at(0, true)], &ramps_neg);
    assert!(out_neg.iter().all(|v| v.is_finite()));
    // Negative attack duration saturates to 0 frames -> instant attack + 0-frame decay -> sustain 0.5.
    assert!(
        (out_neg[0] - 0.5).abs() < 1e-6,
        "negative duration must saturate to 0 frames"
    );
}

#[test]
fn mid_segment_curve_edit_during_live_migration_is_continuous() {
    // Plan A starts a 64-frame linear attack (curve == 0.0).
    let plan_a = prepared_env(64, 64, 0.25, 64, EnvelopeShaping::LINEAR);
    // Plan B edits all curves mid-attack (including linear -> extreme curved).
    let plan_b = prepared_env(
        64,
        64,
        0.25,
        64,
        EnvelopeShaping {
            time_scale: EnvelopeTimeScale::UNITY,
            attack_curve: bipolar(1.0),
            decay_curve: bipolar(-1.0),
            release_curve: bipolar(1.0),
        },
    );

    let mut state = NodeState::initial(&plan_a);
    // Run the first 32 frames of Attack under Plan A (linear).
    let first_half = run_block(&plan_a, &mut state, 32, &[gate_at(0, true)], &[]);
    // Migrate state directly to Plan B mid-attack (as `render/migration.rs` does).
    let second_half = run_block(&plan_b, &mut state, 32, &[], &[]);

    // Frame 31 was 31/64; frame 32 must continue linearly at 32/64 (zero jump/click!).
    assert!(
        (first_half[31] - 31.0 / 64.0).abs() < 1e-6,
        "frame 31 under plan A: {}",
        first_half[31]
    );
    assert!(
        (second_half[0] - 32.0 / 64.0).abs() < 1e-6,
        "mid-attack migration jumped to {} instead of continuing linearly at 0.5",
        second_half[0]
    );

    // At frame 64, Attack finishes and hands over to Decay using Plan B's decay_curve = -1.0.
    let decay = run_block(&plan_b, &mut state, 64, &[], &[]);
    assert_eq!(decay[0], 1.0, "decay starts at exact 1.0");
    let expected_decay_mid = 1.0 + (0.25 - 1.0) * (1.0 - 0.5_f32.powf(5.0));
    assert!(
        (decay[32] - expected_decay_mid).abs() < 1e-6,
        "new decay curve must apply at next segment transition: got {}, expected {expected_decay_mid}",
        decay[32]
    );

    // Gate off starts Release using Plan B's release_curve = +1.0.
    let release = run_block(&plan_b, &mut state, 64, &[gate_at(0, false)], &[]);
    assert_eq!(release[0], 0.25);
    let expected_rel_mid = 0.25 * (1.0 - 0.5_f32.powf(5.0));
    assert!(
        (release[32] - expected_rel_mid).abs() < 1e-6,
        "new release curve must apply on release edge: got {}, expected {expected_rel_mid}",
        release[32]
    );
}
