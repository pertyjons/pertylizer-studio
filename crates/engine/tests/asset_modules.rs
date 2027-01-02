//! Stage 2C asset-backed sound module tests:
//! - Band-limited mip-mapped Wavetable (built-in banks, custom PCM wavetables, warp modes)
//! - Sample-backed GranularOsc (root key, pitch tracking, direction, scan rate, boundaries)
//! - Sample-backed Convolver (mono/stereo WAV IR, normalization, 4 s duration cap, table identity)

use perty_engine::{
    compile::{RenderConfig, compile},
    inserts::{ConvolverDecay, ConvolverSettings, ConvolverSource, ImpulseResponse},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, PlanDeclarations, PortId, SignalDomain,
        parameters,
    },
    offline::{OfflineEvent, render_offline},
    profile::HostProfile,
    quantities::{
        ChannelLayout, Gain, MidiNote, Milliseconds, NormalizedValue, Octaves, ParameterValue,
        PitchCents, SampleRate, Seconds, VoiceCount,
    },
    sample::{PreparedSample, SampleRef},
    schedule::CompiledPayload,
    settings::SettingsUpdate,
    time::{FrameCount, PlanPosition, SampleTime},
    voice::{
        GrainSourceKind, GrainWindow, GranularOscSettings, PlayDirection, WavetableSelect,
        WavetableSettings, WavetableSource, WavetableWarp,
    },
};

const RATE: SampleRate = SampleRate::DVD_QUALITY;

fn host() -> HostProfile {
    HostProfile::harness(RATE, FrameCount::new(64), ChannelLayout::Stereo).expect("valid profile")
}

fn compile_ok(ir: &GraphIr) -> perty_engine::plan::CompiledPlan {
    let outcome = compile(ir, &RenderConfig::new(host()));
    outcome.into_plan().expect("expected plan to compile")
}

fn render_voice_mono(ir: &GraphIr, pitch_hz: f32, quanta: usize) -> Vec<f32> {
    let plan = compile_ok(ir);
    let pitch = ParameterValue::new(pitch_hz).expect("finite pitch");
    let pitch_slot = plan
        .resolve_parameter(NodeId::new(1), parameters::SAMPLER_PITCH)
        .expect("pitch slot");
    let trigger_slot = plan
        .resolve_parameter(NodeId::new(1), parameters::SAMPLER_TRIGGER)
        .expect("trigger slot");
    let events = [
        OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::SetParameter {
                slot: pitch_slot,
                value: pitch,
            },
        ),
        OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::SetParameter {
                slot: trigger_slot,
                value: ParameterValue::ONE,
            },
        ),
    ];
    let stereo = render_offline(
        plan,
        FrameCount::new((quanta * 64) as u64),
        PlanPosition::ZERO,
        &events,
    )
    .expect("offline render");
    stereo.as_chunks::<2>().0.iter().map(|f| f[0]).collect()
}

fn dft_magnitude(samples: &[f32], freq_hz: f64, sr: f64) -> f64 {
    let n = samples.len();
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in samples.iter().enumerate() {
        // Hann window to avoid spectral leakage.
        let w = 0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / n as f64).cos());
        let phase = std::f64::consts::TAU * freq_hz * i as f64 / sr;
        re += f64::from(s) * w * phase.cos();
        im -= f64::from(s) * w * phase.sin();
    }
    (re * re + im * im).sqrt() / (n as f64 * 0.25)
}

#[test]
fn wavetable_mip_levels_suppress_high_note_aliasing() {
    // Built-in Basic bank at position=0.5 is a sawtooth wave. At 6000 Hz @ 48 kHz, harmonics 1..3
    // (6, 12, 18 kHz) are below Nyquist (24 kHz) while harmonics >= 4 would alias into sub-6 kHz
    // bins if not band-limited.
    let settings = WavetableSettings {
        source: WavetableSource::Bank(WavetableSelect::Basic),
        position: NormalizedValue::new(0.5).unwrap(),
        warp_mode: WavetableWarp::None,
        warp_amount: NormalizedValue::ZERO,
        detune: PitchCents::ZERO,
        octave: Octaves::ZERO,
        level: Gain::UNITY,
        glide_time: Seconds::ZERO,
    };
    let ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Wavetable { settings },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
        .declaring(PlanDeclarations {
            voices_per_instrument: VoiceCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();

    // Use a non-subharmonic frequency (5513 Hz @ 48 kHz) so aliased harmonics land well below 5 kHz.
    let rendered = render_voice_mono(&ir, 5513.0, 48);
    let analysis = &rendered[512..2560];
    let fundamental = dft_magnitude(analysis, 5513.0, 48_000.0);
    assert!(
        fundamental > 0.3,
        "expected strong fundamental at 5513 Hz, got {fundamental}"
    );
    // Check sub-fundamental aliased bins (5*5513 = 27565 -> folds to 20435, 8*5513 = 44104 -> folds to 3896 Hz,
    // 9*5513 = 49617 -> folds to 1617 Hz).
    let alias_3896 = dft_magnitude(analysis, 3896.0, 48_000.0);
    let alias_1617 = dft_magnitude(analysis, 1617.0, 48_000.0);
    assert!(
        alias_3896 < fundamental * 0.015,
        "expected band-limited alias at 3896 Hz < -36 dB, got {alias_3896} vs fund {fundamental}"
    );
    assert!(
        alias_1617 < fundamental * 0.015,
        "expected band-limited alias at 1617 Hz < -36 dB, got {alias_1617} vs fund {fundamental}"
    );
}

#[test]
fn wavetable_custom_pcm_sample_morphs_and_refuses_invalid_geometry() {
    // 2 waves of 256 samples: wave 0 = pure sine, wave 1 = 3rd harmonic sine.
    let frame_size = 256_usize;
    let mut pcm = Vec::with_capacity(frame_size * 2);
    for i in 0..frame_size {
        let p = std::f32::consts::TAU * i as f32 / frame_size as f32;
        pcm.push(p.sin());
    }
    for i in 0..frame_size {
        let p = std::f32::consts::TAU * i as f32 / frame_size as f32;
        pcm.push((3.0 * p).sin());
    }
    let sample = PreparedSample::prepare(pcm, ChannelLayout::Mono, RATE).unwrap();

    let build = |position: f32, fs: u16, waves: u16| {
        let settings = WavetableSettings {
            source: WavetableSource::Sample {
                sample: SampleRef::new(0),
                frame_size: fs,
                waves,
            },
            position: NormalizedValue::new(position).unwrap(),
            warp_mode: WavetableWarp::None,
            warp_amount: NormalizedValue::ZERO,
            detune: PitchCents::ZERO,
            octave: Octaves::ZERO,
            level: Gain::UNITY,
            glide_time: Seconds::ZERO,
        };
        GraphIr::builder()
            .sample(sample.clone())
            .node(
                NodeId::new(1),
                IrNodeKind::Wavetable { settings },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(1),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap()
    };

    // Position 0.0 -> strong 440 Hz, negligible 1320 Hz.
    let at_zero = render_voice_mono(&build(0.0, 256, 2), 440.0, 48);
    let a0 = &at_zero[512..2560];
    assert!(dft_magnitude(a0, 440.0, 48_000.0) > 0.7);
    assert!(dft_magnitude(a0, 1320.0, 48_000.0) < 0.02);

    // Position 1.0 -> negligible 440 Hz, strong 1320 Hz.
    let at_one = render_voice_mono(&build(1.0, 256, 2), 440.0, 48);
    let a1 = &at_one[512..2560];
    assert!(dft_magnitude(a1, 440.0, 48_000.0) < 0.02);
    assert!(dft_magnitude(a1, 1320.0, 48_000.0) > 0.7);

    // Invalid geometries must be refused cleanly at compile time.
    for (bad_fs, bad_waves) in [(100, 2), (32, 2), (256, 0), (256, 3)] {
        let ir = build(0.0, bad_fs, bad_waves);
        let outcome = compile(&ir, &RenderConfig::new(host()));
        assert!(
            outcome.plan().is_err(),
            "expected refusal for frame_size={bad_fs}, waves={bad_waves}"
        );
    }
}

#[test]
fn wavetable_warp_modes_produce_distinct_finite_output() {
    let render_mode = |mode: WavetableWarp, amount: f32| {
        let settings = WavetableSettings {
            source: WavetableSource::Bank(WavetableSelect::Basic),
            position: NormalizedValue::ZERO,
            warp_mode: mode,
            warp_amount: NormalizedValue::new(amount).unwrap(),
            detune: PitchCents::ZERO,
            octave: Octaves::ZERO,
            level: Gain::UNITY,
            glide_time: Seconds::ZERO,
        };
        let ir = GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Wavetable { settings },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(1),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap();
        render_voice_mono(&ir, 220.0, 16)
    };

    let base = render_mode(WavetableWarp::None, 0.0);
    let mut outputs = vec![(WavetableWarp::None, base)];
    for mode in [
        WavetableWarp::Sync,
        WavetableWarp::Bend,
        WavetableWarp::Fold,
        WavetableWarp::Pwm,
    ] {
        let out = render_mode(mode, 0.6);
        assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 2.0));
        for (prev_mode, prev) in &outputs {
            let max_diff = out
                .iter()
                .zip(prev.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_diff > 0.05,
                "warp mode {mode:?} should differ from {prev_mode:?} (max_diff={max_diff})"
            );
        }
        outputs.push((mode, out));
    }
}

#[test]
fn granular_osc_plays_pcm_sample_with_pitch_tracking_direction_and_scan_rate() {
    // 0.25 s PCM sample with a distinctive 440 Hz sine embedded inside.
    let n = 12_000_usize;
    let pcm: Vec<f32> = (0..n)
        .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin())
        .collect();
    let sample = PreparedSample::prepare(pcm, ChannelLayout::Mono, RATE).unwrap();

    let build = |pitch_tracking: bool, direction: PlayDirection, scan_rate: f32, freeze: bool| {
        let settings = GranularOscSettings {
            grain_size: Milliseconds::new(80.0).unwrap(),
            density: NormalizedValue::new(0.2).unwrap(),
            position: NormalizedValue::new(0.3).unwrap(),
            pos_spread: NormalizedValue::ZERO,
            pitch_spread: NormalizedValue::ZERO,
            pan_spread: NormalizedValue::ZERO,
            freeze,
            window: GrainWindow::Trapezoid,
            source: GrainSourceKind::Sample {
                sample: SampleRef::new(0),
                root_key: MidiNote::new(69).unwrap(), // A4 = 440 Hz
            },
            level: Gain::UNITY,
            glide_time: Seconds::ZERO,
            pitch_tracking,
            direction,
            scan_rate: Gain::new(scan_rate).unwrap(),
        };
        GraphIr::builder()
            .sample(sample.clone())
            .node(
                NodeId::new(1),
                IrNodeKind::GranularOsc { settings },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(1),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap()
    };

    // 1. Pitch tracking ON at A5 (880 Hz) doubles playback speed -> 880 Hz output.
    let tracked_a5 = render_voice_mono(&build(true, PlayDirection::Forward, 0.0, true), 880.0, 48);
    let tracked_880 = dft_magnitude(&tracked_a5[512..2560], 880.0, 48_000.0);
    assert!(
        tracked_880 > 0.25,
        "expected tracked A5 grain at 880 Hz, got {tracked_880}"
    );

    // 2. Pitch tracking OFF at A3 vs A5 produces identical bit-for-bit audio at native 440 Hz.
    let fixed_ir = build(false, PlayDirection::Forward, 0.0, true);
    let fixed_a3 = render_voice_mono(&fixed_ir, 220.0, 24);
    let fixed_a5 = render_voice_mono(&fixed_ir, 880.0, 24);
    assert_eq!(fixed_a3, fixed_a5);
    let fixed_440 = dft_magnitude(&fixed_a5[256..1280], 440.0, 48_000.0);
    assert!(
        fixed_440 > 0.2,
        "expected native 440 Hz when pitch_tracking=false, got {fixed_440}"
    );

    // 3. Reverse direction on a monotonic ramp sample produces decreasing grain output.
    let ramp: Vec<f32> = (0..n).map(|i| i as f32 / n as f32).collect();
    let ramp_sample = PreparedSample::prepare(ramp, ChannelLayout::Mono, RATE).unwrap();
    let ramp_ir = |dir: PlayDirection| {
        let settings = GranularOscSettings {
            grain_size: Milliseconds::new(80.0).unwrap(),
            density: NormalizedValue::ZERO,
            position: NormalizedValue::new(0.5).unwrap(),
            pos_spread: NormalizedValue::ZERO,
            pitch_spread: NormalizedValue::ZERO,
            pan_spread: NormalizedValue::ZERO,
            freeze: true,
            window: GrainWindow::Trapezoid,
            source: GrainSourceKind::Sample {
                sample: SampleRef::new(0),
                root_key: MidiNote::new(69).unwrap(),
            },
            level: Gain::UNITY,
            glide_time: Seconds::ZERO,
            pitch_tracking: false,
            direction: dir,
            scan_rate: Gain::UNITY,
        };
        GraphIr::builder()
            .sample(ramp_sample.clone())
            .node(
                NodeId::new(1),
                IrNodeKind::GranularOsc { settings },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(1),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap()
    };
    let fwd = render_voice_mono(&ramp_ir(PlayDirection::Forward), 440.0, 48);
    let rev = render_voice_mono(&ramp_ir(PlayDirection::Reverse), 440.0, 48);
    // On the flat top of the 80 ms (3840-sample) trapezoid window (samples 600..2400):
    assert!(
        fwd[2400] > fwd[600] + 0.05,
        "forward ramp should rise: {} -> {}",
        fwd[600],
        fwd[2400]
    );
    assert!(
        rev[2400] < rev[600] - 0.05,
        "reverse ramp should fall: {} -> {}",
        rev[600],
        rev[2400]
    );

    // 4. Non-zero scan_rate moves the read position over time when unfrozen (64 quanta = 4096 samples,
    // spanning multiple grain spawns at density=0.2).
    let static_scan =
        render_voice_mono(&build(true, PlayDirection::Forward, 0.0, false), 440.0, 64);
    let moving_scan =
        render_voice_mono(&build(true, PlayDirection::Forward, 2.0, false), 440.0, 64);
    assert_ne!(static_scan, moving_scan);
}

#[test]
fn convolver_sample_ir_supports_mono_and_true_stereo_and_enforces_duration_cap() {
    let run_convolver = |sample: PreparedSample,
                         frames: u32,
                         channels: ChannelLayout,
                         normalize: bool|
     -> Vec<f32> {
        let settings = ConvolverSettings {
            source: ConvolverSource::Sample {
                sample: SampleRef::new(0),
                frames,
                channels,
                normalize,
            },
            mix: NormalizedValue::MAX,
            pre_delay: Milliseconds::ZERO,
            decay: ConvolverDecay::FULL,
            brightness: NormalizedValue::MAX,
            dynamic: NormalizedValue::ZERO,
        };
        let ir = GraphIr::builder()
            .sample(sample)
            .node(
                NodeId::new(1),
                IrNodeKind::Impulse {
                    position: PlanPosition::ZERO,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Convolver { settings },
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
        let plan = compile_ok(&ir);
        render_offline(plan, FrameCount::new(2048), PlanPosition::ZERO, &[]).expect("render")
    };

    // 1. Mono scaled Dirac delta with normalize=true -> unity impulse at frame 511 on both L and R.
    let mut mono_ir = vec![0.0_f32; 1024];
    mono_ir[0] = 0.25;
    let mono_sample = PreparedSample::prepare(mono_ir, ChannelLayout::Mono, RATE).unwrap();
    let mono_out = run_convolver(mono_sample, 1024, ChannelLayout::Mono, true);
    assert!(
        (mono_out[511 * 2] - 1.0).abs() < 1e-4,
        "expected normalized mono Dirac = 1.0 at frame 511, got {}",
        mono_out[511 * 2]
    );
    assert!(
        (mono_out[511 * 2 + 1] - 1.0).abs() < 1e-4,
        "expected R to match L for mono IR"
    );

    // 2. True stereo WAV IR: L has impulse at 0, R has impulse at 40 -> L peaks at 511, R peaks at 551!
    let mut stereo_ir = vec![0.0_f32; 1024 * 2];
    stereo_ir[0] = 1.0; // L at offset 0
    stereo_ir[40 * 2 + 1] = 1.0; // R at offset 40
    let stereo_sample = PreparedSample::prepare(stereo_ir, ChannelLayout::Stereo, RATE).unwrap();
    let stereo_out = run_convolver(stereo_sample, 1024, ChannelLayout::Stereo, false);
    assert!(
        (stereo_out[511 * 2] - 1.0).abs() < 1e-4,
        "L impulse at 511: {}",
        stereo_out[511 * 2]
    );
    assert!(
        stereo_out[511 * 2 + 1].abs() < 1e-4,
        "R silent at 511: {}",
        stereo_out[511 * 2 + 1]
    );
    assert!(
        stereo_out[551 * 2].abs() < 1e-4,
        "L silent at 551: {}",
        stereo_out[551 * 2]
    );
    assert!(
        (stereo_out[551 * 2 + 1] - 1.0).abs() < 1e-4,
        "R impulse at 551: {}",
        stereo_out[551 * 2 + 1]
    );

    // 3. Duration cap (> 4.0 s @ 48 kHz = 192,001 frames) is refused at compile time.
    let too_long = vec![0.0_f32; 192_001];
    let long_sample = PreparedSample::prepare(too_long, ChannelLayout::Mono, RATE).unwrap();
    let bad_settings = ConvolverSettings {
        source: ConvolverSource::Sample {
            sample: SampleRef::new(0),
            frames: 192_001,
            channels: ChannelLayout::Mono,
            normalize: true,
        },
        mix: NormalizedValue::MAX,
        pre_delay: Milliseconds::ZERO,
        decay: ConvolverDecay::FULL,
        brightness: NormalizedValue::MAX,
        dynamic: NormalizedValue::ZERO,
    };
    let bad_ir = GraphIr::builder()
        .sample(long_sample)
        .node(
            NodeId::new(1),
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Convolver {
                settings: bad_settings,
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
    let outcome = compile(&bad_ir, &RenderConfig::new(host()));
    assert!(
        outcome.plan().is_err(),
        "convolver IR longer than 4 s must be refused"
    );

    // 4. Changing sample IR content (different digest) is refused by live settings update.
    let sample_a = PreparedSample::prepare(vec![0.5; 256], ChannelLayout::Mono, RATE).unwrap();
    let sample_b = PreparedSample::prepare(vec![0.25; 256], ChannelLayout::Mono, RATE).unwrap();
    let make_ir = |s: PreparedSample| {
        let settings = ConvolverSettings {
            source: ConvolverSource::Sample {
                sample: SampleRef::new(0),
                frames: 256,
                channels: ChannelLayout::Mono,
                normalize: false,
            },
            mix: NormalizedValue::MAX,
            pre_delay: Milliseconds::ZERO,
            decay: ConvolverDecay::FULL,
            brightness: NormalizedValue::MAX,
            dynamic: NormalizedValue::ZERO,
        };
        GraphIr::builder()
            .sample(s)
            .node(
                NodeId::new(1),
                IrNodeKind::Impulse {
                    position: PlanPosition::ZERO,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Convolver { settings },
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
    let ir_a = make_ir(sample_a);
    let ir_b = make_ir(sample_b);
    let plan_a = std::sync::Arc::new(compile_ok(&ir_a));
    assert!(
        SettingsUpdate::prepare(&plan_a, &ir_b, &RenderConfig::new(host())).is_err(),
        "swapping to a different sample IR with different digest must refuse live update"
    );

    // Unused import check helper: ensure Generated still compiles smoothly alongside Sample.
    let _ = ConvolverSource::Generated(ImpulseResponse::Room);

    // 5. Asymmetric stereo IR (L=0.5 impulse at 0, R=0.0) with normalize=true must normalize L
    // to 1.0 (NOT +3 dB = 1.414) using max-channel L2 energy.
    let mut asym = vec![0.0_f32; 512 * 2];
    asym[0] = 0.5;
    let asym_sample = PreparedSample::prepare(asym, ChannelLayout::Stereo, RATE).unwrap();
    let asym_out = run_convolver(asym_sample, 512, ChannelLayout::Stereo, true);
    assert!(
        (asym_out[511 * 2] - 1.0).abs() < 1e-4,
        "asymmetric stereo IR L should normalize to unity 1.0, got {}",
        asym_out[511 * 2]
    );
    assert!(asym_out[511 * 2 + 1].abs() < 1e-4);

    // 6. Decay trims sample IR length: impulse placed at offset 400 in a 512-frame IR is
    // audible at decay=1.0 (512 frames) and trimmed away at decay=0.5 (256 frames).
    let mut late = vec![0.0_f32; 512];
    late[400] = 1.0;
    let late_sample = PreparedSample::prepare(late, ChannelLayout::Mono, RATE).unwrap();
    let render_decay = |decay: f32| {
        let settings = ConvolverSettings {
            source: ConvolverSource::Sample {
                sample: SampleRef::new(0),
                frames: 512,
                channels: ChannelLayout::Mono,
                normalize: false,
            },
            mix: NormalizedValue::MAX,
            pre_delay: Milliseconds::ZERO,
            decay: ConvolverDecay::new(decay).unwrap(),
            brightness: NormalizedValue::MAX,
            dynamic: NormalizedValue::ZERO,
        };
        let ir = GraphIr::builder()
            .sample(late_sample.clone())
            .node(
                NodeId::new(1),
                IrNodeKind::Impulse {
                    position: PlanPosition::ZERO,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Convolver { settings },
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
        let plan = compile_ok(&ir);
        render_offline(plan, FrameCount::new(1536), PlanPosition::ZERO, &[]).unwrap()
    };
    let full_decay = render_decay(1.0);
    let half_decay = render_decay(0.5);
    assert!((full_decay[(511 + 400) * 2] - 1.0).abs() < 1e-4);
    assert!(half_decay[(511 + 400) * 2].abs() < 1e-4);

    // 7. Sample-rate mismatch on Convolver sample IR is refused cleanly at compile time.
    let wrong_rate =
        PreparedSample::prepare(vec![1.0; 256], ChannelLayout::Mono, SampleRate::CD_QUALITY)
            .unwrap();
    let bad_rate_ir = GraphIr::builder()
        .sample(wrong_rate)
        .node(
            NodeId::new(1),
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Convolver {
                settings: ConvolverSettings {
                    source: ConvolverSource::Sample {
                        sample: SampleRef::new(0),
                        frames: 256,
                        channels: ChannelLayout::Mono,
                        normalize: false,
                    },
                    mix: NormalizedValue::MAX,
                    pre_delay: Milliseconds::ZERO,
                    decay: ConvolverDecay::FULL,
                    brightness: NormalizedValue::MAX,
                    dynamic: NormalizedValue::ZERO,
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
    assert!(
        compile(&bad_rate_ir, &RenderConfig::new(host()))
            .plan()
            .is_err()
    );
}

#[test]
fn wavetable_2048_top_mip_and_warp_modes_suppress_high_pitch_aliasing() {
    // 1. 2048-sample custom wavetable with equal fundamental + 2nd harmonic played at 13,000 Hz @ 48 kHz:
    // 2nd harmonic is 26,000 Hz (aliases to 22,000 Hz unless top mip reaches harmonic limit 1).
    let frame_size = 2048_usize;
    let pcm: Vec<f32> = (0..frame_size)
        .map(|i| {
            let p = std::f32::consts::TAU * i as f32 / frame_size as f32;
            0.5 * p.sin() + 0.5 * (2.0 * p).sin()
        })
        .collect();
    let sample = PreparedSample::prepare(pcm, ChannelLayout::Mono, RATE).unwrap();
    let ir_2048 = GraphIr::builder()
        .sample(sample)
        .node(
            NodeId::new(1),
            IrNodeKind::Wavetable {
                settings: WavetableSettings {
                    source: WavetableSource::Sample {
                        sample: SampleRef::new(0),
                        frame_size: 2048,
                        waves: 1,
                    },
                    position: NormalizedValue::ZERO,
                    warp_mode: WavetableWarp::None,
                    warp_amount: NormalizedValue::ZERO,
                    detune: PitchCents::ZERO,
                    octave: Octaves::ZERO,
                    level: Gain::UNITY,
                    glide_time: Seconds::ZERO,
                },
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
        .declaring(PlanDeclarations {
            voices_per_instrument: VoiceCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let out_2048 = render_voice_mono(&ir_2048, 13_000.0, 48);
    let analysis = &out_2048[512..2560];
    let fund = dft_magnitude(analysis, 13_000.0, 48_000.0);
    let alias_22k = dft_magnitude(analysis, 22_000.0, 48_000.0);
    assert!(fund > 0.3, "expected 13 kHz fundamental, got {fund}");
    assert!(
        alias_22k < fund * 0.015,
        "2048-sample top mip must suppress 2nd harmonic foldback at 22 kHz ({alias_22k} vs {fund})"
    );

    // 2. Fold on 5 kHz sine at full warp_amount must keep Carson-bounded sidebands from aliasing
    // at 13 kHz (7th harmonic 35 kHz folded across 24 kHz Nyquist).
    let make_warp = |mode: WavetableWarp, amount: f32| {
        GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Wavetable {
                    settings: WavetableSettings {
                        source: WavetableSource::Bank(WavetableSelect::Basic),
                        position: NormalizedValue::ZERO,
                        warp_mode: mode,
                        warp_amount: NormalizedValue::new(amount).unwrap(),
                        detune: PitchCents::ZERO,
                        octave: Octaves::ZERO,
                        level: Gain::UNITY,
                        glide_time: Seconds::ZERO,
                    },
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(1),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap()
    };
    let fold_out = render_voice_mono(&make_warp(WavetableWarp::Fold, 1.0), 5_000.0, 48);
    let fold_slice = &fold_out[512..2560];
    let fold_fund = dft_magnitude(fold_slice, 5_000.0, 48_000.0);
    let fold_alias = dft_magnitude(fold_slice, 13_000.0, 48_000.0);
    assert!(
        fold_alias < fold_fund * 0.05,
        "5 kHz full Fold must not fold 7th harmonic to 13 kHz ({fold_alias} vs {fold_fund})"
    );

    // 3. Sync at 5 kHz with max warp_amount (mult=8 -> 40 kHz carrier > Nyquist) must suppress
    // the above-Nyquist carrier instead of folding to 8 kHz.
    let sync_out = render_voice_mono(&make_warp(WavetableWarp::Sync, 1.0), 5_000.0, 48);
    let sync_peak = sync_out[512..2560]
        .iter()
        .fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        sync_peak < 1e-5,
        "above-Nyquist Sync carrier must be suppressed, got peak {sync_peak}"
    );
}

#[test]
fn granular_osc_oversampling_preserves_pitch_and_scan_and_clamps_endpoints_without_bouncing() {
    use perty_engine::oversampling::InstrumentRate;
    use perty_engine::tuning::PreparedTuning;

    // 1. 440 Hz PCM sample played at A4 across Base (1x), Double (2x), and Quadruple (4x)
    // oversampling must preserve exact 440 Hz pitch (not 880 / 1760 Hz!).
    let n = 12_000_usize;
    let pcm: Vec<f32> = (0..n)
        .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin())
        .collect();
    let sample = PreparedSample::prepare(pcm, ChannelLayout::Mono, RATE).unwrap();

    for (rate_mode, pitch_tracking) in [
        (InstrumentRate::Base, true),
        (InstrumentRate::Double, true),
        (InstrumentRate::Quadruple, true),
        (InstrumentRate::Double, false),
    ] {
        let settings = GranularOscSettings {
            grain_size: Milliseconds::new(80.0).unwrap(),
            density: NormalizedValue::new(0.2).unwrap(),
            position: NormalizedValue::new(0.25).unwrap(),
            pos_spread: NormalizedValue::ZERO,
            pitch_spread: NormalizedValue::ZERO,
            pan_spread: NormalizedValue::ZERO,
            freeze: true,
            window: GrainWindow::Trapezoid,
            source: GrainSourceKind::Sample {
                sample: SampleRef::new(0),
                root_key: MidiNote::new(69).unwrap(),
            },
            level: Gain::UNITY,
            glide_time: Seconds::ZERO,
            pitch_tracking,
            direction: PlayDirection::Forward,
            scan_rate: Gain::UNITY,
        };
        let ir = GraphIr::builder()
            .sample(sample.clone())
            .instrument_scope(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
                Seconds::ZERO,
                rate_mode,
            )
            .node(
                NodeId::new(1),
                IrNodeKind::GranularOsc { settings },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
            .declaring(PlanDeclarations {
                voices_per_instrument: VoiceCount::measured(1),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap();
        let out = render_voice_mono(&ir, 440.0, 48);
        let mag_440 = dft_magnitude(&out[512..2560], 440.0, 48_000.0);
        let mag_880 = dft_magnitude(&out[512..2560], 880.0, 48_000.0);
        assert!(
            mag_440 > 0.2 && mag_440 > mag_880 * 4.0,
            "{rate_mode:?} (track={pitch_tracking}): expected 440 Hz ({mag_440}) >> 880 Hz ({mag_880})"
        );
    }

    // 2. Endpoint clamping: Reverse starting at position=0.02 on a monotonic ramp must reach 0.0
    // and stay clamped at 0.0 rather than bouncing forward to positive values.
    let ramp: Vec<f32> = (0..n).map(|i| i as f32 / n as f32).collect();
    let ramp_sample = PreparedSample::prepare(ramp, ChannelLayout::Mono, RATE).unwrap();
    let rev_near_zero = GraphIr::builder()
        .sample(ramp_sample.clone())
        .node(
            NodeId::new(1),
            IrNodeKind::GranularOsc {
                settings: GranularOscSettings {
                    grain_size: Milliseconds::new(80.0).unwrap(),
                    density: NormalizedValue::ZERO,
                    position: NormalizedValue::new(0.02).unwrap(),
                    pos_spread: NormalizedValue::ZERO,
                    pitch_spread: NormalizedValue::ZERO,
                    pan_spread: NormalizedValue::ZERO,
                    freeze: true,
                    window: GrainWindow::Trapezoid,
                    source: GrainSourceKind::Sample {
                        sample: SampleRef::new(0),
                        root_key: MidiNote::new(69).unwrap(),
                    },
                    level: Gain::UNITY,
                    glide_time: Seconds::ZERO,
                    pitch_tracking: false,
                    direction: PlayDirection::Reverse,
                    scan_rate: Gain::UNITY,
                },
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
        .declaring(PlanDeclarations {
            voices_per_instrument: VoiceCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let rev_out = render_voice_mono(&rev_near_zero, 440.0, 48);
    // Start frame = 0.02 * 12000 = 240; by frame 600 it has reached frame 0 and must stay 0.0!
    assert!(
        rev_out[600..2000].iter().all(|&v| v.abs() < 1e-5),
        "reverse grain at start endpoint must clamp at 0 instead of bouncing forward"
    );

    // 3. Scanning at position=0.75 wraps cleanly instead of stalling at 1.0 across the cycle.
    let scan_ir = GraphIr::builder()
        .sample(ramp_sample)
        .node(
            NodeId::new(1),
            IrNodeKind::GranularOsc {
                settings: GranularOscSettings {
                    grain_size: Milliseconds::new(20.0).unwrap(),
                    density: NormalizedValue::new(0.2).unwrap(),
                    position: NormalizedValue::new(0.75).unwrap(),
                    pos_spread: NormalizedValue::ZERO,
                    pitch_spread: NormalizedValue::ZERO,
                    pan_spread: NormalizedValue::ZERO,
                    freeze: false,
                    window: GrainWindow::Trapezoid,
                    source: GrainSourceKind::Sample {
                        sample: SampleRef::new(0),
                        root_key: MidiNote::new(69).unwrap(),
                    },
                    level: Gain::UNITY,
                    glide_time: Seconds::ZERO,
                    pitch_tracking: false,
                    direction: PlayDirection::Forward,
                    scan_rate: Gain::UNITY,
                },
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
        .declaring(PlanDeclarations {
            voices_per_instrument: VoiceCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    // At density=0.2, grains spawn every ~2308 samples (0, 2308, 4616). At scan_rate=1.0,
    // grain 3 starts at `(9000 + 4616) % 12000 = 1616` (~0.135 on the ramp), well below grain 1 (0.75)!
    let scan_out = render_voice_mono(&scan_ir, 440.0, 96);
    let early_max = scan_out[200..600]
        .iter()
        .fold(0.0_f32, |m, v| m.max(v.abs()));
    let wrapped_max = scan_out[4750..5400]
        .iter()
        .fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        early_max > 0.5 && wrapped_max > 0.05 && wrapped_max < 0.35,
        "scan at position=0.75 must wrap cleanly to low ramp values (early_max={early_max}, wrapped_max={wrapped_max})"
    );
}

#[test]
fn granular_pcm_position_one_starts_at_final_frame_for_reverse_playback() {
    // Asymmetric ramp 0..1 over 12,000 frames: position=1.0 with freeze & reverse must start
    // at the high end (~1.0), NOT wrap around to frame 0 (Codex M3).
    let len = 12_000_usize;
    let ramp: Vec<f32> = (0..len).map(|i| i as f32 / (len - 1) as f32).collect();
    let sample = PreparedSample::prepare(ramp, ChannelLayout::Mono, RATE).unwrap();
    let ir = GraphIr::builder()
        .sample(sample)
        .node(
            NodeId::new(1),
            IrNodeKind::GranularOsc {
                settings: GranularOscSettings {
                    grain_size: Milliseconds::new(80.0).unwrap(),
                    density: NormalizedValue::new(0.5).unwrap(),
                    position: NormalizedValue::FULL,
                    pos_spread: NormalizedValue::ZERO,
                    pitch_spread: NormalizedValue::ZERO,
                    pan_spread: NormalizedValue::ZERO,
                    freeze: true,
                    window: GrainWindow::Trapezoid,
                    source: GrainSourceKind::Sample {
                        sample: SampleRef::new(0),
                        root_key: MidiNote::new(69).unwrap(),
                    },
                    level: Gain::UNITY,
                    glide_time: Seconds::ZERO,
                    pitch_tracking: false,
                    direction: PlayDirection::Reverse,
                    scan_rate: Gain::new(0.0).unwrap(),
                },
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(2), IrNodeKind::MonoSum, ExecutionScope::Global)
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
        .declaring(PlanDeclarations {
            voices_per_instrument: VoiceCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let out = render_voice_mono(&ir, 440.0, 24);
    let peak = out[300..1_200].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        peak > 0.7,
        "PCM granular at position=1.0 in reverse must start near end of ramp, peak={peak}"
    );
}

#[test]
fn short_convolver_sample_ir_preserves_initial_impulse_under_minimum_decay() {
    // 10-frame Dirac impulse IR trimmed by decay=0.1 -> 1 frame (Codex M4):
    // fade_len must clamp to ir_samples - 1 = 0 so frame 0 is NEVER zeroed out.
    for (channels, frames_data) in [
        (ChannelLayout::Mono, {
            let mut v = vec![0.0_f32; 10];
            v[0] = 1.0;
            v
        }),
        (ChannelLayout::Stereo, {
            let mut v = vec![0.0_f32; 20];
            v[0] = 1.0;
            v[1] = 1.0;
            v
        }),
    ] {
        for normalize in [false, true] {
            let sample = PreparedSample::prepare(frames_data.clone(), channels, RATE).unwrap();
            let ir = GraphIr::builder()
                .sample(sample)
                .node(
                    NodeId::new(1),
                    IrNodeKind::Impulse {
                        position: PlanPosition::ZERO,
                    },
                    ExecutionScope::Global,
                )
                .node(
                    NodeId::new(2),
                    IrNodeKind::Convolver {
                        settings: ConvolverSettings {
                            source: ConvolverSource::Sample {
                                sample: SampleRef::new(0),
                                frames: 10,
                                channels,
                                normalize,
                            },
                            mix: NormalizedValue::FULL,
                            pre_delay: Milliseconds::ZERO,
                            decay: ConvolverDecay::new(0.1).unwrap(),
                            brightness: NormalizedValue::FULL,
                            dynamic: NormalizedValue::ZERO,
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
            let plan = compile_ok(&ir);
            let out = render_offline(plan, FrameCount::new(1024), PlanPosition::ZERO, &[])
                .expect("renders");
            let peak = out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
            assert!(
                peak > 0.5,
                "1-frame trimmed IR ({channels:?}, normalize={normalize}) must preserve impulse, peak={peak}"
            );
        }
    }
}
