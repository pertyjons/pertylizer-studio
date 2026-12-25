//! Phase 2 end-to-end integration falsifiers (A2.1, A2.2, A2.6, A2.7):
//! - `SpectralBlur` & `GranularFx` initial `freeze: true` capture + runtime quantum-rate `freeze`
//! - `PhaseVocoder`, `SpectralBlur`, and `Convolver` exact algorithmic latency & dry/wet alignment
//! - Global tempo-synced `Lfo` external `retrigger` while transport is playing
//! - `Reverb` sample-rate-invariant damping across 48 kHz vs 192 kHz

mod common;

use common::{OUTPUT, SOURCE};
use perty_engine::compile::{RenderConfig, compile};
use perty_engine::controller::BipolarValue;
use perty_engine::inserts::{
    ConvolverDecay, ConvolverSettings, FftSizeOption, GranularFxSettings, ImpulseResponse,
    PhaseVocoderSettings, ReverbSettings, SpectralBlurSettings,
};
use perty_engine::ir::{
    ChannelTag, ExecutionScope, GraphIr, IrNodeKind, LfoPolarity, LfoTempoSync, LfoWaveform,
    NodeId, PortId, SignalDomain, parameters,
};
use perty_engine::node::{AMPLIFIER_CONTROL, timing_of};
use perty_engine::offline::{OfflineEvent, render_offline};
use perty_engine::profile::HostProfile;
use perty_engine::quantities::{
    Amplitude, BeatDivision, ChannelLayout, Hertz, Milliseconds, NormalizedValue, ParameterValue,
    PhaseOffset, SampleRate, Seconds, Semitones,
};
use perty_engine::schedule::CompiledPayload;
use perty_engine::tempo::Bpm;
use perty_engine::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime};

const GAIN: NodeId = NodeId::new(9);
const FX: NodeId = NodeId::new(10);
const TRIGGER: NodeId = NodeId::new(11);
const AMP: NodeId = NodeId::new(12);

fn norm(v: f32) -> NormalizedValue {
    NormalizedValue::new(v).expect("normalized")
}

fn render_stereo_chain(
    source: IrNodeKind,
    fx_kind: IrNodeKind,
    rate: SampleRate,
    frames: usize,
) -> Vec<f32> {
    let ir = GraphIr::builder()
        .node(SOURCE, source, ExecutionScope::Global)
        .node(FX, fx_kind, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (FX, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (FX, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("valid chain");
    let prof =
        HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo).expect("profile");
    let plan = compile(&ir, &RenderConfig::new(prof))
        .into_plan()
        .expect("compile");
    render_offline(
        plan,
        FrameCount::new(frames as u64),
        PlanPosition::ZERO,
        &[],
    )
    .expect("render")
}

#[test]
fn global_tempo_synced_lfo_retriggers_on_external_gate_while_playing() {
    // 120 BPM = 2 beats/sec = 24_000 frames/beat at 48 kHz.
    // A 120 BPM quarter-note Sawtooth LFO completes 1 cycle every 24_000 frames.
    // A 2 Hz Unipolar Square gate (offset 0.25 -> rises at 0.25 s = 12_000 frames, and every 0.5 s)
    //Wait: use a 4 Hz Unipolar Square gate with phase_offset=0.25:
    // At phase_offset=0.25, square starts at 0.0 and rises to 1.0 at frame 6000 (0.125 s = 0.25 beats)!
    // Wait: Unipolar square is 1.0 for phase < 0.5 and 0.0 for phase >= 0.5, so phase_offset=0.75 starts at 0.0
    // and rises to 1.0 at phase 1.0 (0.25 cycles = 6000 frames for a 2 Hz square!).
    let rate = SampleRate::DVD_QUALITY;
    let synced_lfo = IrNodeKind::Lfo {
        restart_on_assignment: true,
        waveform: LfoWaveform::Sawtooth,
        rate: Hertz::new(99.0).unwrap(),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Unipolar,
        tempo_sync: Some(LfoTempoSync::new(
            Bpm::new(120.0).unwrap(),
            BeatDivision::QUARTER,
        )),
        seed: None,
    };
    // 2 Hz unipolar square with phase_offset=0.75: low for frames 0..6000, rises to 1.0 at frame 6000, stays high until 18000.
    let gate_lfo = IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Square,
        rate: Hertz::new(2.0).unwrap(),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::new(0.75).unwrap(),
        polarity: LfoPolarity::Unipolar,
        tempo_sync: None,
        seed: None,
    };

    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(TRIGGER, gate_lfo, ExecutionScope::Global)
        .node(FX, synced_lfo, ExecutionScope::Global)
        .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (TRIGGER, PortId::FIRST),
            (FX, PortId::new(0)),
            SignalDomain::Control,
        )
        .connect(
            (SOURCE, PortId::FIRST),
            (AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (FX, PortId::FIRST),
            (AMP, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMP, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("valid tempo-synced LFO retrigger graph");

    let prof =
        HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Mono).expect("profile");
    let plan = compile(&ir, &RenderConfig::new(prof))
        .into_plan()
        .expect("compile");
    let out =
        render_offline(plan, FrameCount::new(12_000), PlanPosition::ZERO, &[]).expect("render");

    // Just before frame 6000, unipolar sawtooth phase is 0.25 -> output ~0.25.
    let before = out[5998];
    assert!(
        (before - 0.25).abs() < 0.02,
        "expected ~0.25 before external retrigger, got {before}"
    );
    // Around frame 6000 (6000 or 6001 due to f64 step rounding), the 2 Hz square rises to 1.0,
    // resetting the tempo-synced LFO phase to 0.0 -> output ~0.0.
    let at_trigger = out[6002];
    assert!(
        at_trigger < 0.01,
        "external retrigger must reset tempo-synced LFO phase to 0.0, got {at_trigger}"
    );
    // 6000 frames later (frame 11999, well across many quanta), phase must be ~0.25, NOT ~0.50!
    let after = out[11_999];
    assert!(
        (after - 0.25).abs() < 0.02,
        "tempo-synced LFO must continue smoothly from latched sync_origin (expected ~0.25, got {after})"
    );
}

#[test]
fn spectral_and_convolver_declare_exact_latency_and_align_dry_wet() {
    let rate = SampleRate::DVD_QUALITY;

    // 1. Convolver declared latency = 511 frames, dry aligned at frame 511.
    let conv_dry = IrNodeKind::Convolver {
        settings: ConvolverSettings {
            ir_type: ImpulseResponse::Room,
            mix: norm(0.0),
            pre_delay: Milliseconds::ZERO,
            decay: ConvolverDecay::new(0.3).unwrap(),
            brightness: norm(0.8),
            dynamic: norm(0.0),
        },
    };
    assert_eq!(timing_of(conv_dry, rate).latency, FrameCount::new(511));
    let out_conv_dry = render_stereo_chain(
        IrNodeKind::Impulse {
            position: PlanPosition::ZERO,
        },
        conv_dry,
        rate,
        2048,
    );
    for frame in 0..2048 {
        let l = out_conv_dry[frame * 2];
        let r = out_conv_dry[frame * 2 + 1];
        if frame == 511 {
            assert_eq!(l, 1.0, "Convolver dry impulse must land at frame 511");
            assert_eq!(r, 1.0);
        } else {
            assert_eq!(l, 0.0, "Convolver dry must be silent at frame {frame}");
            assert_eq!(r, 0.0);
        }
    }

    // Partial mix=0.5 must have zero pre-echo before frame 511 and simultaneous onset at frame 511.
    let conv_half = IrNodeKind::Convolver {
        settings: ConvolverSettings {
            ir_type: ImpulseResponse::Room,
            mix: norm(0.5),
            pre_delay: Milliseconds::ZERO,
            decay: ConvolverDecay::new(0.3).unwrap(),
            brightness: norm(0.8),
            dynamic: norm(0.0),
        },
    };
    let out_conv_half = render_stereo_chain(
        IrNodeKind::Impulse {
            position: PlanPosition::ZERO,
        },
        conv_half,
        rate,
        2048,
    );
    assert!(
        out_conv_half[..511 * 2].iter().all(|&v| v == 0.0),
        "Convolver mix=0.5 must not leak unaligned dry audio before frame 511"
    );
    assert!(
        out_conv_half[511 * 2].abs() >= 0.45,
        "Convolver mix=0.5 dry+wet onset must arrive at frame 511"
    );

    // 2. PhaseVocoder and SpectralBlur declared latency = N - 1 for all FFT sizes, dry & wet aligned.
    for size in [
        FftSizeOption::Fft512,
        FftSizeOption::Fft1024,
        FftSizeOption::Fft2048,
        FftSizeOption::Fft4096,
    ] {
        let expected_latency = (size.size() - 1) as u64;
        let pv = IrNodeKind::PhaseVocoder {
            settings: PhaseVocoderSettings {
                pitch_shift: Semitones::ZERO,
                freeze: false,
                fft_size: size,
                mix: norm(0.5),
            },
        };
        let blur = IrNodeKind::SpectralBlur {
            settings: SpectralBlurSettings {
                fft_size: size,
                blur_time: norm(0.0),
                blur_freq: norm(0.0),
                freeze: false,
                mix: norm(0.5),
            },
        };
        assert_eq!(
            timing_of(pv, rate).latency,
            FrameCount::new(expected_latency)
        );
        assert_eq!(
            timing_of(blur, rate).latency,
            FrameCount::new(expected_latency)
        );
    }

    // Measure impulse response for Size512 (latency = 511) on both PhaseVocoder and SpectralBlur.
    for (label, kind) in [
        (
            "PhaseVocoder",
            IrNodeKind::PhaseVocoder {
                settings: PhaseVocoderSettings {
                    pitch_shift: Semitones::ZERO,
                    freeze: false,
                    fft_size: FftSizeOption::Fft512,
                    mix: norm(0.5),
                },
            },
        ),
        (
            "SpectralBlur",
            IrNodeKind::SpectralBlur {
                settings: SpectralBlurSettings {
                    fft_size: FftSizeOption::Fft512,
                    blur_time: norm(0.0),
                    blur_freq: norm(0.0),
                    freeze: false,
                    mix: norm(0.5),
                },
            },
        ),
    ] {
        let out = render_stereo_chain(
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            kind,
            rate,
            1024,
        );
        assert!(
            out[0].abs() < 1e-6,
            "{label} mix=0.5 must not emit unaligned dry impulse at frame 0 (got {})",
            out[0]
        );
        let (peak_frame, peak_val) = (0..1024)
            .map(|f| (f, out[f * 2].abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert_eq!(
            peak_frame, 511,
            "{label} aligned mix=0.5 impulse peak must land at frame 511 (peak={peak_val})"
        );
        assert!(
            peak_val > 0.85,
            "{label} aligned dry+wet impulse must sum constructively at frame 511 (got {peak_val})"
        );
    }
}

#[test]
fn spectral_blur_and_granular_fx_capture_initial_freeze_and_respond_to_runtime_freeze() {
    let rate = SampleRate::DVD_QUALITY;

    let render_gated = |fx_kind: IrNodeKind,
                        freq: f32,
                        total_frames: u64,
                        silence_at: u64,
                        freeze_param: perty_engine::ir::ParameterId,
                        freeze_events: &[(u64, f32)]|
     -> Vec<f32> {
        let ir = GraphIr::builder()
            .node(
                SOURCE,
                IrNodeKind::Sine {
                    frequency: Hertz::new(freq).unwrap(),
                    amplitude: Amplitude::new(0.5).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                GAIN,
                IrNodeKind::Channel {
                    fader: Amplitude::UNITY,
                    pan: BipolarValue::ZERO,
                    muted: false,
                },
                ExecutionScope::Channel(ChannelTag::FIRST),
            )
            .node(FX, fx_kind, ExecutionScope::Global)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (GAIN, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (GAIN, PortId::FIRST),
                (FX, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (FX, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("valid gated FX graph");
        let prof = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo)
            .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("compile");
        let mute_slot = plan.channels().first().expect("one channel").mute;
        let freeze_slot = plan
            .resolve_parameter(FX, freeze_param)
            .expect("freeze slot");
        let mut events = vec![OfflineEvent::new(
            SampleTime::new(silence_at),
            CompiledPayload::SetParameter {
                slot: mute_slot,
                value: ParameterValue::ONE,
            },
        )];
        for &(at, val) in freeze_events {
            events.push(OfflineEvent::new(
                SampleTime::new(at),
                CompiledPayload::SetParameter {
                    slot: freeze_slot,
                    value: ParameterValue::new(val).unwrap(),
                },
            ));
        }
        events.sort_by_key(|ev| ev.time());
        render_offline(
            plan,
            FrameCount::new(total_frames),
            PlanPosition::ZERO,
            &events,
        )
        .expect("render")
    };

    let rms_range = |samples: &[f32], start_frame: usize, end_frame: usize| -> f32 {
        let slice = &samples[start_frame * 2..end_frame * 2];
        let sum: f32 = slice.iter().map(|v| v * v).sum();
        (sum / slice.len() as f32).sqrt()
    };

    // 1a. SpectralBlur authored with freeze=true captures first full 512-frame window then sustains.
    let blur_init = render_gated(
        IrNodeKind::SpectralBlur {
            settings: SpectralBlurSettings {
                fft_size: FftSizeOption::Fft512,
                blur_time: norm(0.2),
                blur_freq: norm(0.0),
                freeze: true,
                mix: norm(1.0),
            },
        },
        375.0,
        5120,
        1280,
        parameters::SPECTRAL_BLUR_FREEZE,
        &[],
    );
    assert!(
        rms_range(&blur_init, 3200, 4800) > 0.05,
        "SpectralBlur authored with freeze=true must capture initial window and sustain audio"
    );

    // 1b. SpectralBlur runtime toggle false -> true (frame 768) -> false (frame 3200).
    let blur_rt = render_gated(
        IrNodeKind::SpectralBlur {
            settings: SpectralBlurSettings {
                fft_size: FftSizeOption::Fft512,
                blur_time: norm(0.2),
                blur_freq: norm(0.0),
                freeze: false,
                mix: norm(1.0),
            },
        },
        375.0,
        5632,
        1280,
        parameters::SPECTRAL_BLUR_FREEZE,
        &[(768, 1.0), (3200, 0.0)],
    );
    assert!(
        rms_range(&blur_rt, 2200, 3100) > 0.05,
        "SpectralBlur runtime freeze=1.0 must sustain frozen spectrum during silence"
    );
    assert!(
        rms_range(&blur_rt, 4800, 5600) < 1e-4,
        "SpectralBlur runtime freeze=0.0 must release and decay to silence"
    );

    // 2a. GranularFx authored with freeze=true captures full 0.5 s (24_000-frame) buffer then sustains.
    let gran_init = render_gated(
        IrNodeKind::GranularFx {
            settings: GranularFxSettings {
                buffer: Seconds::new(0.5).unwrap(),
                grain_size: Milliseconds::new(30.0).unwrap(),
                density: norm(0.7),
                position: norm(0.1),
                pos_spread: norm(0.0),
                pitch_spread: norm(0.0),
                pan_spread: norm(0.0),
                freeze: true,
                mix: norm(1.0),
            },
        },
        440.0,
        64_000,
        26_000,
        parameters::GRANULAR_FX_FREEZE,
        &[],
    );
    assert!(
        rms_range(&gran_init, 50_000, 62_000) > 0.05,
        "GranularFx authored with freeze=true must capture initial buffer and sustain grains"
    );

    // 2b. GranularFx runtime toggle false -> true (frame 25_000) -> false (frame 40_000).
    let gran_rt = render_gated(
        IrNodeKind::GranularFx {
            settings: GranularFxSettings {
                buffer: Seconds::new(0.5).unwrap(),
                grain_size: Milliseconds::new(30.0).unwrap(),
                density: norm(0.7),
                position: norm(0.1),
                pos_spread: norm(0.0),
                pitch_spread: norm(0.0),
                pan_spread: norm(0.0),
                freeze: false,
                mix: norm(1.0),
            },
        },
        440.0,
        80_000,
        26_000,
        parameters::GRANULAR_FX_FREEZE,
        &[(25_000, 1.0), (40_000, 0.0)],
    );
    assert!(
        rms_range(&gran_rt, 32_000, 39_000) > 0.05,
        "GranularFx runtime freeze=1.0 must sustain frozen grains during silence"
    );
    assert!(
        rms_range(&gran_rt, 72_000, 79_000) < 1e-4,
        "GranularFx runtime freeze=0.0 must overwrite buffer with silence and decay"
    );

    // 3. Frame-zero runtime freeze=1.0 on authored `freeze: false` must lock empty state immediately
    // without entering initial-capture on either SpectralBlur or GranularFx.
    let blur_f0 = render_gated(
        IrNodeKind::SpectralBlur {
            settings: SpectralBlurSettings {
                fft_size: FftSizeOption::Fft512,
                blur_time: norm(0.2),
                blur_freq: norm(0.0),
                freeze: false,
                mix: norm(1.0),
            },
        },
        375.0,
        2048,
        2048,
        parameters::SPECTRAL_BLUR_FREEZE,
        &[(0, 1.0)],
    );
    assert!(
        blur_f0.iter().all(|v| v.abs() < 1e-6),
        "frame-zero runtime freeze on authored-unfrozen SpectralBlur must not capture post-freeze audio"
    );

    let gran_f0 = render_gated(
        IrNodeKind::GranularFx {
            settings: GranularFxSettings {
                buffer: Seconds::new(0.5).unwrap(),
                grain_size: Milliseconds::new(30.0).unwrap(),
                density: norm(0.7),
                position: norm(0.0),
                pos_spread: norm(0.0),
                pitch_spread: norm(0.0),
                pan_spread: norm(0.0),
                freeze: false,
                mix: norm(1.0),
            },
        },
        440.0,
        32_000,
        32_000,
        parameters::GRANULAR_FX_FREEZE,
        &[(0, 1.0)],
    );
    assert!(
        gran_f0.iter().all(|v| v.abs() < 1e-6),
        "frame-zero runtime freeze on authored-unfrozen GranularFx must not capture post-freeze audio"
    );

    // 4. Authored `freeze: true` with `blur_time = 1.0` must still release on runtime `freeze = 0.0`.
    let blur_max_release = render_gated(
        IrNodeKind::SpectralBlur {
            settings: SpectralBlurSettings {
                fft_size: FftSizeOption::Fft512,
                blur_time: norm(1.0),
                blur_freq: norm(0.0),
                freeze: true,
                mix: norm(1.0),
            },
        },
        375.0,
        5632,
        1280,
        parameters::SPECTRAL_BLUR_FREEZE,
        &[(3200, 0.0)],
    );
    assert!(
        rms_range(&blur_max_release, 2000, 3100) > 0.05,
        "SpectralBlur authored freeze=true at blur_time=1.0 must sustain captured audio"
    );
    assert!(
        rms_range(&blur_max_release, 4800, 5600) < 1e-4,
        "SpectralBlur runtime freeze=0.0 at blur_time=1.0 must release captured audio"
    );

    // 5. Midpoint value `0.5` resolves to `1.0` (frozen) under `ThresholdedBoolean` (`>= 0.5`).
    let blur_midpoint = render_gated(
        IrNodeKind::SpectralBlur {
            settings: SpectralBlurSettings {
                fft_size: FftSizeOption::Fft512,
                blur_time: norm(0.2),
                blur_freq: norm(0.0),
                freeze: false,
                mix: norm(1.0),
            },
        },
        375.0,
        4096,
        1280,
        parameters::SPECTRAL_BLUR_FREEZE,
        &[(768, 0.5)],
    );
    assert!(
        rms_range(&blur_midpoint, 2200, 3800) > 0.05,
        "ThresholdedBoolean midpoint 0.5 must resolve to frozen (>= 0.5)"
    );
}

#[test]
fn oversampled_instrument_reports_exact_insert_latency_and_refuses_odd_voice_latency() {
    use perty_engine::diagnostics::CompileError;
    use perty_engine::oversampling::InstrumentRate;

    let rate = SampleRate::DVD_QUALITY;
    let inserts: [(&str, IrNodeKind, u64); 3] = [
        (
            "Convolver",
            IrNodeKind::Convolver {
                settings: ConvolverSettings {
                    ir_type: ImpulseResponse::Room,
                    mix: norm(0.5),
                    pre_delay: Milliseconds::ZERO,
                    decay: ConvolverDecay::new(0.3).unwrap(),
                    brightness: norm(0.8),
                    dynamic: norm(0.0),
                },
            },
            511,
        ),
        (
            "PhaseVocoder",
            IrNodeKind::PhaseVocoder {
                settings: PhaseVocoderSettings {
                    pitch_shift: Semitones::ZERO,
                    freeze: false,
                    fft_size: FftSizeOption::Fft512,
                    mix: norm(0.5),
                },
            },
            511,
        ),
        (
            "SpectralBlur",
            IrNodeKind::SpectralBlur {
                settings: SpectralBlurSettings {
                    fft_size: FftSizeOption::Fft512,
                    blur_time: norm(0.2),
                    blur_freq: norm(0.0),
                    freeze: false,
                    mix: norm(0.5),
                },
            },
            511,
        ),
    ];

    for oversampling in [InstrumentRate::Double, InstrumentRate::Quadruple] {
        for (label, insert_kind, insert_latency) in inserts {
            // 1. Oversampled voice feeding a 1x global/channel insert compiles with exact total latency.
            let channel_graph = GraphIr::builder()
                .node(
                    SOURCE,
                    IrNodeKind::Sine {
                        frequency: Hertz::new(440.0).unwrap(),
                        amplitude: Amplitude::new(0.5).unwrap(),
                    },
                    ExecutionScope::Voice,
                )
                .node(
                    GAIN,
                    IrNodeKind::Channel {
                        fader: Amplitude::UNITY,
                        pan: BipolarValue::ZERO,
                        muted: false,
                    },
                    ExecutionScope::Channel(ChannelTag::FIRST),
                )
                .node(FX, insert_kind, ExecutionScope::Global)
                .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (SOURCE, PortId::FIRST),
                    (GAIN, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (GAIN, PortId::FIRST),
                    (FX, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (FX, PortId::FIRST),
                    (OUTPUT, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .instrument_scope(
                    ExecutionScope::Voice,
                    common::twelve_tet(),
                    Seconds::ZERO,
                    oversampling,
                )
                .build()
                .expect("valid oversampled instrument + 1x insert graph");
            let prof = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo)
                .expect("profile");
            let compiled = compile(&channel_graph, &RenderConfig::new(prof))
                .into_plan()
                .unwrap_or_else(|e| {
                    panic!(
                        "{label} in global scope after {oversampling:?} voice must compile: {e:?}"
                    )
                });
            let expected = FrameCount::new(
                FrameCount::QUANTUM.as_u64() + oversampling.latency().as_u64() + insert_latency,
            );
            assert_eq!(
                compiled.added_latency(),
                expected,
                "{label} after {oversampling:?} voice must declare decimator + insert latency"
            );

            // 2. Placing an odd-latency insert directly inside a 2x/4x voice scope fails closed
            // under ADR-0106's integer base-frame latency invariant.
            let voice_graph = GraphIr::builder()
                .node(
                    SOURCE,
                    IrNodeKind::Sine {
                        frequency: Hertz::new(440.0).unwrap(),
                        amplitude: Amplitude::new(0.5).unwrap(),
                    },
                    ExecutionScope::Voice,
                )
                .node(FX, insert_kind, ExecutionScope::Voice)
                .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (SOURCE, PortId::FIRST),
                    (FX, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (FX, PortId::FIRST),
                    (OUTPUT, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .instrument_scope(
                    ExecutionScope::Voice,
                    common::twelve_tet(),
                    Seconds::ZERO,
                    oversampling,
                )
                .build()
                .expect("valid IR");
            let err = compile(&voice_graph, &RenderConfig::new(prof))
                .into_plan()
                .expect_err("odd oversampled latency in voice scope must fail closed");
            assert!(
                matches!(err, CompileError::FractionalInstrumentLatency { node } if node == FX),
                "{label} in {oversampling:?} voice scope must return FractionalInstrumentLatency, got {err:?}"
            );
        }
    }
}

#[test]
fn reverb_damping_is_sample_rate_invariant() {
    // Feed a 40 ms gated tone burst at 6 kHz vs 300 Hz through Reverb with high damping (0.9)
    // and measure late-tail RMS over [150 ms .. 350 ms].
    // Under the old unscaled per-sample law, 192 kHz has a 4x higher low-pass cutoff (~4.8 kHz
    // vs ~1.2 kHz at 48 kHz), making the 6 kHz late tail >15 dB brighter than at 48 kHz.
    let tail_db = |sr: f32, tone_hz: f32| -> f32 {
        let rate = SampleRate::new(sr).unwrap();
        let q = QUANTUM_FRAMES as usize;
        let total_frames = ((0.38 * sr) as usize).div_ceil(q) * q;
        let mute_at = ((0.04 * sr) as u64 / u64::from(QUANTUM_FRAMES)) * u64::from(QUANTUM_FRAMES);
        let ir = GraphIr::builder()
            .node(
                SOURCE,
                IrNodeKind::Sine {
                    frequency: Hertz::new(tone_hz).unwrap(),
                    amplitude: Amplitude::new(0.5).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                GAIN,
                IrNodeKind::Channel {
                    fader: Amplitude::UNITY,
                    pan: BipolarValue::ZERO,
                    muted: false,
                },
                ExecutionScope::Channel(ChannelTag::FIRST),
            )
            .node(
                FX,
                IrNodeKind::Reverb {
                    settings: ReverbSettings {
                        room_size: norm(0.7),
                        pre_delay: Seconds::ZERO,
                        damping: norm(0.9),
                        width: norm(0.8),
                        mix: norm(1.0),
                        decay: norm(0.85),
                        diffusion: norm(0.5),
                        low_cut: Hertz::new(20.0).unwrap(),
                    },
                },
                ExecutionScope::Global,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (GAIN, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (GAIN, PortId::FIRST),
                (FX, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (FX, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("valid reverb burst graph");
        let prof = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo)
            .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(prof))
            .into_plan()
            .expect("compile");
        let mute_slot = plan.channels().first().expect("channel").mute;
        let out = render_offline(
            plan,
            FrameCount::new(total_frames as u64),
            PlanPosition::ZERO,
            &[OfflineEvent::new(
                SampleTime::new(mute_at),
                CompiledPayload::SetParameter {
                    slot: mute_slot,
                    value: ParameterValue::ONE,
                },
            )],
        )
        .expect("render");
        let start = (0.15 * sr) as usize;
        let end = (0.35 * sr) as usize;
        let mean_sq = (start..end)
            .map(|f| f64::from(out[f * 2]).powi(2))
            .sum::<f64>()
            / (end - start) as f64;
        (10.0 * mean_sq.max(1e-24).log10()) as f32
    };

    let hf_attenuation_48k = tail_db(48_000.0, 6_000.0) - tail_db(48_000.0, 300.0);
    let hf_attenuation_192k = tail_db(192_000.0, 6_000.0) - tail_db(192_000.0, 300.0);
    // High damping must strongly attenuate 6 kHz relative to 300 Hz at both rates (>20 dB).
    assert!(
        hf_attenuation_48k < -20.0 && hf_attenuation_192k < -20.0,
        "expected strong high-frequency damping at both rates (48k={hf_attenuation_48k:.2} dB, 192k={hf_attenuation_192k:.2} dB)"
    );
    assert!(
        (hf_attenuation_48k - hf_attenuation_192k).abs() < 3.0,
        "Reverb damping high-frequency attenuation drifted across sample rates: 48 kHz = {hf_attenuation_48k:.2} dB vs 192 kHz = {hf_attenuation_192k:.2} dB"
    );
}
