//! Frame positioning and unpatched/negative CV at the terminating stages.
mod common;
use perty_engine::compile::{RenderConfig, compile};
use perty_engine::controller::BipolarValue;
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain, parameters,
};
use perty_engine::offline::{OfflineEvent, render_offline};
use perty_engine::quantities::{
    Amplitude, ChannelLayout, NormalizedValue, ParameterValue, SampleRate,
};
use perty_engine::schedule::CompiledPayload;
use perty_engine::time::{FrameCount, PlanPosition, SampleTime};

#[test]
fn stereo_velocity_controls_land_on_the_same_frame_on_both_channels() {
    let source = NodeId::new(1);
    let stage = NodeId::new(2);
    let output = NodeId::new(3);
    let ir = GraphIr::builder()
        .node(
            source,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(
            stage,
            IrNodeKind::StereoVelocityScaler {
                sensitivity: NormalizedValue::FULL,
            },
            ExecutionScope::Global,
        )
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (source, PortId::FIRST),
            (stage, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (stage, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("graph");
    let plan = compile(
        &ir,
        &RenderConfig::new(common::profile(256, ChannelLayout::Stereo)),
    )
    .into_plan()
    .expect("plan");
    let slot = plan
        .resolve_parameter(stage, parameters::VELOCITY_SCALER_VELOCITY)
        .expect("velocity");
    let events = [OfflineEvent::new(
        SampleTime::new(19),
        CompiledPayload::SetParameter {
            slot,
            value: ParameterValue::new(0.25).expect("value"),
        },
    )];
    let samples =
        render_offline(plan, FrameCount::new(256), PlanPosition::ZERO, &events).expect("render");
    for (frame, pair) in samples.as_chunks::<2>().0.iter().enumerate() {
        assert_eq!(
            *pair,
            if frame < 19 { [1.0; 2] } else { [0.25; 2] },
            "frame {frame}"
        );
    }
}

#[test]
fn voice_amplifier_uses_unity_for_unpatched_cv_and_clamps_negative_cv() {
    use perty_engine::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    let source = NodeId::new(1);
    let stage = NodeId::new(2);
    let output = NodeId::new(3);
    let control = NodeId::new(4);
    for cv in [None, Some(-0.7), Some(0.0), Some(0.3), Some(1.0)] {
        let mut builder = GraphIr::builder()
            .node(
                source,
                IrNodeKind::Constant {
                    level: Amplitude::new(0.7).expect("level"),
                },
                ExecutionScope::Global,
            )
            .node(
                stage,
                IrNodeKind::VoiceAmplifier {
                    level: perty_engine::quantities::Gain::UNITY,
                    pan: BipolarValue::new(0.37).expect("pan"),
                    cv_bipolar: false,
                },
                ExecutionScope::Global,
            )
            .node(output, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (source, PortId::FIRST),
                (stage, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (stage, PortId::FIRST),
                (output, PortId::FIRST),
                SignalDomain::Audio,
            );
        if let Some(cv) = cv {
            let program = ScriptIdentity::new(control, ScriptStateId::new(1), ProjectSeed::new(1))
                .compile_control(
                    &format!("out = {cv}"),
                    SampleRate::new(48_000.0).expect("rate"),
                    &[],
                )
                .expect("script");
            builder = builder.script(program, ExecutionScope::Global).connect(
                (control, PortId::FIRST),
                (stage, PortId::new(1)),
                SignalDomain::Control,
            );
        }
        let plan = compile(
            &builder.build().expect("graph"),
            &RenderConfig::new(common::profile(256, ChannelLayout::Stereo)),
        )
        .into_plan()
        .expect("plan");
        let samples =
            render_offline(plan, FrameCount::new(256), PlanPosition::ZERO, &[]).expect("render");
        let (l, r) = {
            let angle = ((0.37) + 1.0) * std::f32::consts::FRAC_PI_4;
            (
                perty_engine::quantities::Gain::new(angle.cos()).unwrap(),
                perty_engine::quantities::Gain::new(angle.sin()).unwrap(),
            )
        };
        let gain = cv.unwrap_or(1.0_f32).max(0.0);
        let expected = (0.7 * gain * l.as_f32() + 0.7 * gain * r.as_f32()) * 0.5;
        assert!(
            samples
                .iter()
                .all(|sample| sample.to_bits() == expected.to_bits()),
            "CV {cv:?}"
        );
    }
}

#[test]
fn voice_amplifier_authored_level_and_bipolar_cv_work_and_guard_non_finite() {
    use perty_engine::node::kernels::{
        InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, voice_amplifier,
    };
    use perty_engine::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    use perty_engine::time::QuantumTimeline;

    // 1. Authored level and bipolar CV via compiled plan.
    let source = NodeId::new(1);
    let stage = NodeId::new(2);
    let output = NodeId::new(3);
    let control = NodeId::new(4);
    for (level, cv_bipolar, cv) in [
        (0.0_f32, false, 1.0_f32),
        (0.5, false, 1.0),
        (2.0, false, 0.5),
        (1.5, true, -0.7),
        (1.5, false, -0.7),
    ] {
        let program = ScriptIdentity::new(control, ScriptStateId::new(1), ProjectSeed::new(1))
            .compile_control(
                &format!("out = {cv}"),
                SampleRate::new(48_000.0).expect("rate"),
                &[],
            )
            .expect("script");
        let ir = GraphIr::builder()
            .node(
                source,
                IrNodeKind::Constant {
                    level: Amplitude::new(0.5).expect("level"),
                },
                ExecutionScope::Global,
            )
            .node(
                stage,
                IrNodeKind::VoiceAmplifier {
                    level: perty_engine::quantities::Gain::new(level).expect("level"),
                    pan: BipolarValue::ZERO,
                    cv_bipolar,
                },
                ExecutionScope::Global,
            )
            .node(output, IrNodeKind::Output, ExecutionScope::Global)
            .script(program, ExecutionScope::Global)
            .connect(
                (source, PortId::FIRST),
                (stage, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (control, PortId::FIRST),
                (stage, PortId::new(1)),
                SignalDomain::Control,
            )
            .connect(
                (stage, PortId::FIRST),
                (output, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("graph");
        let plan = compile(
            &ir,
            &RenderConfig::new(common::profile(256, ChannelLayout::Mono)),
        )
        .into_plan()
        .expect("plan");
        let samples =
            render_offline(plan, FrameCount::new(64), PlanPosition::ZERO, &[]).expect("render");
        let effective_cv = if cv_bipolar { cv } else { cv.max(0.0) };
        let pan_gain = std::f32::consts::FRAC_PI_4.cos();
        let expected = 0.5 * level * effective_cv * pan_gain;
        for (frame, &sample) in samples.iter().enumerate() {
            assert!(
                (sample - expected).abs() < 1e-6,
                "level={level} bipolar={cv_bipolar} cv={cv} frame={frame}: got {sample}, expected {expected}"
            );
        }
    }

    // 2. Non-finite CV samples are safely sanitized to 0.0 without NaN propagation.
    let prepared = PreparedNode::VoiceAmplifier {
        settings: perty_engine::voice::VoiceAmplifierSettings {
            level: perty_engine::quantities::Gain::UNITY,
            pan: perty_engine::controller::BipolarValue::ZERO,
        },
        gains: (1.0, 1.0),
        cv_bipolar: true,
    };
    let mut state = NodeState::initial(&prepared);
    let audio = [0.5_f32; 4];
    let bad_cv = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5];
    let mut out = [0.0_f32; 4];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs[0] = InputBuffer::Patched(&audio);
    inputs[1] = InputBuffer::Patched(&bad_cv);
    let mut io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out,
        channels: ChannelLayout::Mono,
        inputs,
        timeline: QuantumTimeline::linear(None),
        controls: &[],
        slots: &[],
        samples: &[],
        scripts: perty_engine::script::ScriptResources::default(),
        history: &mut [],
        table: &[],
    };
    voice_amplifier(&prepared, &mut state, &mut io);
    assert_eq!(out[0], 0.0);
    assert_eq!(out[1], 0.0);
    assert_eq!(out[2], 0.0);
    assert!((out[3] - (-0.25)).abs() < 1e-6);

    // 3. Overflow-to-infinity in `level * cv` or `input * gain` must not produce NaN
    //    when multiplied by zero input or zero pan gain (`0.0 * inf = NaN`).
    let overflow_prepared = PreparedNode::VoiceAmplifier {
        settings: perty_engine::voice::VoiceAmplifierSettings {
            level: perty_engine::quantities::Gain::new(f32::MAX).expect("finite"),
            pan: perty_engine::controller::BipolarValue::ZERO,
        },
        gains: (1.0, 0.0),
        cv_bipolar: true,
    };
    let mut overflow_state = NodeState::initial(&overflow_prepared);
    let overflow_audio = [0.0_f32, 2.0, f32::NAN, f32::INFINITY];
    let overflow_cv = [2.0_f32, 1.0, 1.0, 1.0];
    let mut overflow_out = [0.0_f32; 4];
    let mut aux_l = [0.0_f32; 4];
    let mut aux_r = [0.0_f32; 4];
    let mut overflow_inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    overflow_inputs[0] = InputBuffer::Patched(&overflow_audio);
    overflow_inputs[1] = InputBuffer::Patched(&overflow_cv);
    let mut overflow_io = NodeIo {
        assignments: Default::default(),
        auxiliary: [Some(&mut aux_l), Some(&mut aux_r), None],
        sampler_maps: Default::default(),
        out: &mut overflow_out,
        channels: ChannelLayout::Mono,
        inputs: overflow_inputs,
        timeline: QuantumTimeline::linear(None),
        controls: &[],
        slots: &[],
        samples: &[],
        scripts: perty_engine::script::ScriptResources::default(),
        history: &mut [],
        table: &[],
    };
    voice_amplifier(&overflow_prepared, &mut overflow_state, &mut overflow_io);
    for idx in 0..4 {
        assert!(
            overflow_out[idx].is_finite(),
            "mono out[{idx}] must be finite, got {}",
            overflow_out[idx]
        );
        assert!(
            aux_l[idx].is_finite(),
            "aux_l[{idx}] must be finite, got {}",
            aux_l[idx]
        );
        assert!(
            aux_r[idx].is_finite(),
            "aux_r[{idx}] must be finite, got {}",
            aux_r[idx]
        );
    }
    assert_eq!(overflow_out[0], 0.0);
    assert_eq!(aux_r[1], 0.0);
}

fn amplifier_level() -> perty_engine::ir::ParameterId {
    common::setting(perty_engine::node::NodeKindId::VoiceAmplifier, "level")
}

#[test]
fn p05_r001_voice_amplifier_level_quantum_smoothing_passes_predeclared_falsifier() {
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::Hertz;

    const FS: f64 = 44_100.0;
    const F0: f64 = 1_000.0;
    const N: usize = 1024;
    const STEP_AT: u64 = 256;

    // Exact pre-declared Hann-windowed 1024-sample DFT metric from
    // `pertylizer@3363410e:plans/v2/native-catalogue-completion.md`:
    // summed |X[k]|^2 for freq > 4000 Hz divided by summed |X[k]|^2 for 1000 +- 300 Hz.
    let hf_ratio_db = |samples: &[f32]| -> f64 {
        assert_eq!(samples.len(), N);
        let mut hf_energy = 0.0_f64;
        let mut carrier_energy = 0.0_f64;
        for k in 0..=(N / 2) {
            let freq = (k as f64) * FS / (N as f64);
            let want_hf = freq > 4_000.0;
            let want_carrier = (700.0..=1_300.0).contains(&freq);
            if !want_hf && !want_carrier {
                continue;
            }
            let mut re = 0.0_f64;
            let mut im = 0.0_f64;
            for (n, &x) in samples.iter().enumerate() {
                let w = 0.5 * (1.0 - (std::f64::consts::TAU * n as f64 / N as f64).cos());
                let angle = std::f64::consts::TAU * (k as f64) * (n as f64) / (N as f64);
                let wx = f64::from(x) * w;
                re += wx * angle.cos();
                im -= wx * angle.sin();
            }
            let mag2 = re * re + im * im;
            if want_hf {
                hf_energy += mag2;
            }
            if want_carrier {
                carrier_energy += mag2;
            }
        }
        10.0 * (hf_energy / carrier_energy).log10()
    };

    let peak_delta_ratio = |samples: &[f32]| -> f64 {
        let steady_peak_delta = std::f64::consts::TAU * F0 / FS;
        let max_delta = (255..=325)
            .map(|n| (f64::from(samples[n]) - f64::from(samples[n - 1])).abs())
            .fold(0.0_f64, f64::max);
        max_delta / steady_peak_delta
    };

    // Build the `VoiceAmplifier` graph, whose level moves in a straight line over a quantum:
    // Sine(1000 Hz, amp = sqrt(2)) -> VoiceAmplifier(level = 0.0, pan = 0.0) -> Output(Mono).
    // At center pan (`cos(pi/4) = 1/sqrt(2)`), steady-state output at level=1.0 is
    // exact unit-amplitude `sin(2 * pi * 1000 * n / 44100)`.
    let render_smoothed = |block_size: u64| -> Vec<f32> {
        let osc = NodeId::new(1);
        let amp = NodeId::new(2);
        let out = NodeId::new(3);
        let ir = GraphIr::builder()
            .moves(amp, amplifier_level())
            .node(
                osc,
                IrNodeKind::Sine {
                    frequency: Hertz::new(F0 as f32).expect("hz"),
                    amplitude: Amplitude::new(std::f32::consts::SQRT_2).expect("amp"),
                },
                ExecutionScope::Global,
            )
            .node(
                amp,
                IrNodeKind::VoiceAmplifier {
                    level: perty_engine::quantities::Gain::new(0.0).expect("zero"),
                    pan: BipolarValue::ZERO,
                    cv_bipolar: false,
                },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (osc, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (amp, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("graph");
        let rate = SampleRate::new(FS as f32).expect("rate");
        let profile = HostProfile::harness(rate, FrameCount::new(block_size), ChannelLayout::Mono)
            .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .expect("plan");
        let slot = plan
            .resolve_parameter(amp, amplifier_level())
            .expect("voice amplifier level slot");
        let events = [OfflineEvent::new(
            SampleTime::new(STEP_AT),
            CompiledPayload::SetParameter {
                slot,
                value: ParameterValue::ONE,
            },
        )];
        render_offline(plan, FrameCount::new(N as u64), PlanPosition::ZERO, &events)
            .expect("render")
    };

    // Unsmoothed A/B control (`Sine.amplitude`, which steps) for direct contrast.
    let unsmoothed = {
        let osc = NodeId::new(1);
        let out = NodeId::new(2);
        let ir = GraphIr::builder()
            .node(
                osc,
                IrNodeKind::Sine {
                    frequency: Hertz::new(F0 as f32).expect("hz"),
                    amplitude: Amplitude::new(0.0).expect("zero"),
                },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (osc, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("graph");
        let rate = SampleRate::new(FS as f32).expect("rate");
        let profile =
            HostProfile::harness(rate, FrameCount::new(512), ChannelLayout::Mono).expect("profile");
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .expect("plan");
        let slot = plan
            .resolve_parameter(osc, parameters::SINE_AMPLITUDE)
            .expect("sine amplitude slot");
        let events = [OfflineEvent::new(
            SampleTime::new(STEP_AT),
            CompiledPayload::SetParameter {
                slot,
                value: ParameterValue::ONE,
            },
        )];
        render_offline(plan, FrameCount::new(N as u64), PlanPosition::ZERO, &events)
            .expect("render")
    };

    let unsmoothed_db = hf_ratio_db(&unsmoothed);
    let unsmoothed_delta = peak_delta_ratio(&unsmoothed);

    let ref_64 = render_smoothed(64);
    let smoothed_db = hf_ratio_db(&ref_64);
    let smoothed_delta = peak_delta_ratio(&ref_64);

    eprintln!(
        "P05-R001 A/B: step HF={unsmoothed_db:.2} dB peak_delta={unsmoothed_delta:.3}x | \
         ramp HF={smoothed_db:.2} dB peak_delta={smoothed_delta:.3}x"
    );

    // Control verifies the falsifier actually discriminates an unsmoothed step.
    assert!(
        unsmoothed_db > -50.0,
        "unsmoothed step must fail the -50 dB falsifier, got {unsmoothed_db:.2} dB"
    );
    assert!(
        unsmoothed_delta > 1.5,
        "unsmoothed step must fail the 1.5x delta falsifier, got {unsmoothed_delta:.3}x"
    );

    // Pre-declared falsifier clauses (a), (b), and (c):
    assert!(
        smoothed_db < -50.0,
        "P05-R001 falsifier (a) failed: HF ratio {smoothed_db:.2} dB >= -50.0 dB"
    );
    assert!(
        smoothed_delta <= 1.5,
        "P05-R001 falsifier (b) failed: peak delta {smoothed_delta:.3}x > 1.5x"
    );
    for block_size in [37_u64, 256, 512] {
        let rendered = render_smoothed(block_size);
        for (i, (a, b)) in ref_64.iter().zip(rendered.iter()).enumerate() {
            assert_eq!(
                a.to_bits(),
                b.to_bits(),
                "P05-R001 falsifier (c) failed: block_size {block_size} drifted at sample {i}"
            );
        }
    }
}

#[test]
fn voice_output_24bit_noise_shaped_dither_quantizes_shapes_noise_and_resets() {
    use perty_engine::node::kernels::{
        ControlIndex, InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, TimedControl,
        voice_output,
    };
    use perty_engine::output::OutputLimiting;
    use perty_engine::profile::HostProfile;
    use perty_engine::quantities::Hertz;
    use perty_engine::time::{QuantumOffset, QuantumTimeline};

    const FS: f64 = 44_100.0;
    const N: usize = 4096;

    let render_output = |dither: bool, muted: bool, block_size: u64| -> Vec<f32> {
        let osc = NodeId::new(1);
        let stage = NodeId::new(2);
        let out = NodeId::new(3);
        let ir = GraphIr::builder()
            .node(
                osc,
                IrNodeKind::Sine {
                    frequency: Hertz::new(997.0).expect("hz"),
                    amplitude: Amplitude::new(1.0e-4).expect("amp"),
                },
                ExecutionScope::Global,
            )
            .node(
                stage,
                IrNodeKind::VoiceOutput {
                    settings: perty_engine::output::VoiceOutputSettings {
                        level: perty_engine::quantities::Gain::UNITY,
                        pan: BipolarValue::ZERO,
                        mute: muted,
                    },
                    limiting: OutputLimiting::SoftKnee,
                    dither,
                },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (osc, PortId::FIRST),
                (stage, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (stage, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("graph");
        let rate = SampleRate::new(FS as f32).expect("rate");
        let profile =
            HostProfile::harness(rate, FrameCount::new(block_size), ChannelLayout::Stereo)
                .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .expect("plan");
        render_offline(plan, FrameCount::new(N as u64), PlanPosition::ZERO, &[]).expect("render")
    };

    let clean = render_output(false, false, 256);
    let dithered = render_output(true, false, 256);
    let muted_dithered = render_output(true, true, 256);

    // 1. Muted with dither stays exact silence.
    assert!(muted_dithered.iter().all(|&s| s == 0.0));

    // 2. Every dithered sample lands exactly on the 24-bit (2^-23) quantization grid,
    //    and differs from the unquantized signal.
    let mut changed = 0_usize;
    for (&a, &b) in clean.iter().zip(dithered.iter()) {
        assert!(b.is_finite());
        let scaled = f64::from(b) * 8_388_608.0;
        assert_eq!(
            scaled,
            scaled.round(),
            "dithered sample {b} is not on the 24-bit grid"
        );
        if a.to_bits() != b.to_bits() {
            changed += 1;
        }
    }
    assert!(
        changed > N,
        "24-bit dither should quantize low-level signal"
    );

    // 3. First-order noise shaping: error spectrum (dithered - clean) on left channel
    //    has >12 dB more energy at high frequencies (12..20 kHz) than low (0.2..2 kHz).
    let left_err: Vec<f64> = clean
        .as_chunks::<2>()
        .0
        .iter()
        .zip(dithered.as_chunks::<2>().0.iter())
        .map(|(c, d)| f64::from(d[0]) - f64::from(c[0]))
        .collect();
    let mut low_power = 0.0_f64;
    let mut high_power = 0.0_f64;
    for k in 1..=(N / 2) {
        let freq = (k as f64) * FS / (N as f64);
        let in_low = (200.0..=2_000.0).contains(&freq);
        let in_high = (12_000.0..=20_000.0).contains(&freq);
        if !in_low && !in_high {
            continue;
        }
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (n, &e) in left_err.iter().enumerate() {
            let angle = std::f64::consts::TAU * (k as f64) * (n as f64) / (N as f64);
            re += e * angle.cos();
            im -= e * angle.sin();
        }
        let mag2 = re * re + im * im;
        if in_low {
            low_power += mag2;
        } else {
            high_power += mag2;
        }
    }
    let shape_db = 10.0 * (high_power / low_power.max(1e-30)).log10();
    assert!(
        shape_db > 12.0,
        "first-order noise shaping must push error to HF (>12 dB), got {shape_db:.2} dB"
    );

    // 4. Partition invariance across 37, 64, 256, 512 host block sizes.
    for block_size in [37_u64, 64, 512] {
        let other = render_output(true, false, block_size);
        assert!(
            dithered
                .iter()
                .zip(other.iter())
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "dither drifted under block_size {block_size}"
        );
    }

    // 5. Non-finite guard + ControlIndex::RESET clear dither error state cleanly.
    let prepared = PreparedNode::VoiceOutput {
        settings: perty_engine::output::VoiceOutputSettings {
            level: perty_engine::quantities::Gain::new(1.414_213_7).unwrap(),
            pan: perty_engine::controller::BipolarValue::CENTER,
            mute: false,
        },
        threshold: 1.0,
        limiting: OutputLimiting::Unbounded,
        dither: true,
    };
    let mut state = NodeState::initial(&prepared);
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    let bad = [f32::NAN, f32::INFINITY, 0.25, 0.25];
    inputs[0] = InputBuffer::Patched(&bad);
    let mut out = [0.0_f32; 4];
    let mut io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out,
        channels: ChannelLayout::Stereo,
        inputs,
        timeline: QuantumTimeline::linear(None),
        controls: &[],
        slots: &[],
        samples: &[],
        scripts: perty_engine::script::ScriptResources::default(),
        history: &mut [],
        table: &[],
    };
    voice_output(&prepared, &mut state, &mut io);
    assert_eq!(out[2], 0.25, "non-finite input must not latch NaN error");
    assert_eq!(out[3], 0.25, "non-finite input must not latch inf error");

    // Accumulate non-zero dither error then verify ControlIndex::RESET clears it.
    let fractional = [1.0e-7_f32, 1.0e-7_f32];
    inputs[0] = InputBuffer::Patched(&fractional);
    let mut out2 = [0.0_f32; 2];
    let mut io2 = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out2,
        channels: ChannelLayout::Stereo,
        inputs,
        timeline: QuantumTimeline::linear(None),
        controls: &[],
        slots: &[],
        samples: &[],
        scripts: perty_engine::script::ScriptResources::default(),
        history: &mut [],
        table: &[],
    };
    voice_output(&prepared, &mut state, &mut io2);
    assert_ne!(state, NodeState::initial(&prepared));

    let zero = [0.0_f32, 0.0_f32];
    inputs[0] = InputBuffer::Patched(&zero);
    let reset = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let mut out3 = [0.0_f32; 2];
    let mut io3 = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out3,
        channels: ChannelLayout::Stereo,
        inputs,
        timeline: QuantumTimeline::linear(None),
        controls: &reset,
        slots: &[],
        samples: &[],
        scripts: perty_engine::script::ScriptResources::default(),
        history: &mut [],
        table: &[],
    };
    voice_output(&prepared, &mut state, &mut io3);
    assert!(matches!(&state, NodeState::VoiceOutput(memory) if memory.is_clear()));
}

#[test]
fn voice_amplifier_auxiliary_stereo_outputs_carry_panned_left_and_right() {
    let source = NodeId::new(1);
    let amp = NodeId::new(2);
    let term = NodeId::new(3);
    let out = NodeId::new(4);
    let pan = 0.6_f32;
    let level = 0.75_f32;
    let ir = GraphIr::builder()
        .node(
            source,
            IrNodeKind::Constant {
                level: Amplitude::new(0.8).expect("amp"),
            },
            ExecutionScope::Global,
        )
        .node(
            amp,
            IrNodeKind::VoiceAmplifier {
                level: perty_engine::quantities::Gain::new(level).expect("level"),
                pan: BipolarValue::new(pan).expect("pan"),
                cv_bipolar: false,
            },
            ExecutionScope::Global,
        )
        .node(
            term,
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
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (source, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (amp, PortId::new(1)),
            (term, PortId::new(1)),
            SignalDomain::Audio,
        )
        .connect(
            (amp, PortId::new(2)),
            (term, PortId::new(2)),
            SignalDomain::Audio,
        )
        .connect(
            (term, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("graph");
    let plan = compile(
        &ir,
        &RenderConfig::new(common::profile(64, ChannelLayout::Stereo)),
    )
    .into_plan()
    .expect("plan");
    let rendered =
        render_offline(plan, FrameCount::new(64), PlanPosition::ZERO, &[]).expect("render");
    let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
    let center = std::f32::consts::FRAC_PI_4.cos();
    let expected_l = 0.8 * level * angle.cos() * center;
    let expected_r = 0.8 * level * angle.sin() * center;
    for pair in rendered.as_chunks::<2>().0 {
        assert!((pair[0] - expected_l).abs() < 1e-6, "left {}", pair[0]);
        assert!((pair[1] - expected_r).abs() < 1e-6, "right {}", pair[1]);
        assert!(pair[1] > pair[0], "positive pan must favor right channel");
    }
}

/// The three laws of the voice output, on the short path and on the one that events take.
#[test]
fn voice_output_limits_by_its_declared_law() {
    use perty_engine::node::kernels::{
        ControlIndex, InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, TimedControl,
        voice_output,
    };
    use perty_engine::output::OutputLimiting;
    use perty_engine::time::{QuantumOffset, QuantumTimeline};
    let knee = 10.0_f32.powf(-0.3 / 20.0);
    let soft = |x: f32| {
        let excess = (x.abs() - knee).max(0.0);
        let bent = x.abs().min(knee) + (1.0 - knee) * (excess / (1.0 + excess)).tanh();
        bent.copysign(x)
    };
    let samples = [0.0, 0.5, -0.5, 0.96, 0.97, -0.99, 1.0, 1.5, -1.5, 40.0];
    let laws: [(OutputLimiting, &dyn Fn(f32) -> f32); 3] = [
        (OutputLimiting::Unbounded, &|x| x),
        (OutputLimiting::HardClamp, &|x| x.clamp(-1.0, 1.0)),
        (OutputLimiting::SoftKnee, &soft),
    ];
    let reset = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    for (limiting, law) in laws {
        let prepared = PreparedNode::VoiceOutput {
            settings: perty_engine::output::VoiceOutputSettings {
                level: perty_engine::quantities::Gain::new(1.414_213_7).unwrap(),
                pan: perty_engine::controller::BipolarValue::CENTER,
                mute: false,
            },
            threshold: knee,
            limiting,
            dither: false,
        };
        for controls in [&[][..], &reset[..]] {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&samples);
            let mut out = [0.0_f32; 10];
            voice_output(
                &prepared,
                &mut NodeState::initial(&prepared),
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    sampler_maps: Default::default(),
                    out: &mut out,
                    channels: ChannelLayout::Stereo,
                    inputs,
                    timeline: QuantumTimeline::linear(None),
                    controls,
                    slots: &[],
                    samples: &[],
                    scripts: perty_engine::script::ScriptResources::default(),
                    history: &mut [],
                    table: &[],
                },
            );
            for (sample, heard) in samples.iter().zip(out) {
                let expected = law(*sample);
                assert!(
                    (heard - expected).abs() < 1e-6,
                    "{limiting:?} of {sample}: {heard}, expected {expected}"
                );
            }
        }
    }
}
