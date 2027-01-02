//! Stage 3A integration tests: tuned fractional-delay `CombFilter` and 4-operator `FmSynth`.

mod common;

use common::profile;
use perty_core::oscillator::{FmAlgorithm, FmWaveform};
use perty_core::units::{Gain, Hertz, NormalizedValue, Ratio, Seconds};
use perty_engine::compile::{RenderConfig, compile};
use perty_engine::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use perty_engine::offline::{OfflineEvent, render_offline};
use perty_engine::quantities::{ChannelLayout, MidiNote, PitchCents, Velocity};
use perty_engine::schedule::CompiledPayload;
use perty_engine::time::{FrameCount, PlanPosition, SampleTime};
use perty_engine::voice::{CombFilterSettings, FmOperatorSettings, FmSynthSettings, Polarity};

const RATE: f64 = 48_000.0;

fn dft_mag(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    let w = std::f64::consts::TAU * freq_hz / sample_rate;
    for (i, &s) in samples.iter().enumerate() {
        let angle = w * i as f64;
        re += f64::from(s) * angle.cos();
        im -= f64::from(s) * angle.sin();
    }
    (re * re + im * im).sqrt() / samples.len().max(1) as f64
}

fn rms(samples: &[f32]) -> f64 {
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len().max(1) as f64).sqrt()
}

fn render_comb(
    settings: CombFilterSettings,
    frames: u64,
    pitch_cv: Option<f32>,
    feedback_cv: Option<f32>,
    damp_cv: Option<f32>,
    note: Option<u8>,
) -> Vec<f32> {
    let src = NodeId::new(1);
    let comb = NodeId::new(2);
    let env = NodeId::new(3);
    let amp = NodeId::new(4);
    let out = NodeId::new(5);
    let mut b = GraphIr::builder()
        .node(
            src,
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            ExecutionScope::Voice,
        )
        .node(
            comb,
            IrNodeKind::CombFilter { settings },
            ExecutionScope::Voice,
        )
        .node(
            env,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.5).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (src, PortId::FIRST),
            (comb, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (comb, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (env, PortId::FIRST),
            (amp, PortId::new(1)),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(common::compiled_notes(4));
    if let Some(v) = pitch_cv {
        let n = NodeId::new(10);
        b = b
            .node(
                n,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(v).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .connect(
                (n, PortId::FIRST),
                (comb, PortId::new(1)),
                SignalDomain::Control,
            );
    }
    if let Some(v) = feedback_cv {
        let n = NodeId::new(11);
        b = b
            .node(
                n,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(v).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .connect(
                (n, PortId::FIRST),
                (comb, PortId::new(2)),
                SignalDomain::Control,
            );
    }
    if let Some(v) = damp_cv {
        let n = NodeId::new(12);
        b = b
            .node(
                n,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(v).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .connect(
                (n, PortId::FIRST),
                (comb, PortId::new(3)),
                SignalDomain::Control,
            );
    }
    let ir = b.build().expect("valid comb IR");
    let plan = compile(&ir, &RenderConfig::new(profile(128, ChannelLayout::Mono)))
        .into_plan()
        .expect("comb compiles");
    let slot = plan.resolve_note(env).expect("env playable");
    let events = match note {
        Some(key) => vec![OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(key).unwrap(),
                velocity: Velocity::new(1.0).unwrap(),
            },
        )],
        None => Vec::new(),
    };
    render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &events).expect("renders")
}

fn render_fm(
    settings: FmSynthSettings,
    note_on_off: &[(u64, u8, Option<f32>)],
    frames: u64,
    pitch_cv: Option<f32>,
    index_cv: Option<f32>,
    feedback_cv: Option<f32>,
) -> Vec<f32> {
    let fm = NodeId::new(1);
    let env = NodeId::new(2);
    let amp = NodeId::new(3);
    let out = NodeId::new(4);
    let mut b = GraphIr::builder()
        .node(fm, IrNodeKind::FmSynth { settings }, ExecutionScope::Voice)
        .node(
            env,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.25).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (fm, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (env, PortId::FIRST),
            (amp, PortId::new(1)),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Voice, common::twelve_tet())
        .declaring(common::compiled_notes(4));
    if let Some(v) = pitch_cv {
        let n = NodeId::new(10);
        b = b
            .node(
                n,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(v).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .connect(
                (n, PortId::FIRST),
                (fm, PortId::FIRST),
                SignalDomain::Control,
            );
    }
    if let Some(v) = index_cv {
        let n = NodeId::new(11);
        b = b
            .node(
                n,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(v).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .connect(
                (n, PortId::FIRST),
                (fm, PortId::new(1)),
                SignalDomain::Control,
            );
    }
    if let Some(v) = feedback_cv {
        let n = NodeId::new(12);
        b = b
            .node(
                n,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(v).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .connect(
                (n, PortId::FIRST),
                (fm, PortId::new(2)),
                SignalDomain::Control,
            );
    }
    let ir = b.build().expect("valid FM IR");
    let plan = compile(&ir, &RenderConfig::new(profile(128, ChannelLayout::Mono)))
        .into_plan()
        .expect("FM compiles");
    let slot = plan.resolve_note(env).expect("env playable");
    let events: Vec<OfflineEvent> = note_on_off
        .iter()
        .map(|&(at, key, vel)| match vel {
            Some(vel) => OfflineEvent::new(
                SampleTime::new(at),
                CompiledPayload::NoteOn {
                    slot,
                    key: MidiNote::new(key).unwrap(),
                    velocity: Velocity::new(vel).unwrap(),
                },
            ),
            None => OfflineEvent::new(
                SampleTime::new(at),
                CompiledPayload::NoteOff {
                    slot,
                    key: MidiNote::new(key).unwrap(),
                },
            ),
        })
        .collect();
    render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &events).expect("renders")
}

#[test]
fn comb_filter_resonates_at_tuned_pitch_and_polarity_selects_odd_vs_all_harmonics() {
    let base = CombFilterSettings {
        frequency: Hertz::new(440.0).unwrap(),
        key_tracking: NormalizedValue::ZERO,
        polarity: Polarity::Normal,
        feedback: NormalizedValue::new(0.9).unwrap(),
        damping: NormalizedValue::ZERO,
        feedforward: NormalizedValue::ZERO,
        mix: NormalizedValue::FULL,
    };
    let normal = render_comb(base, 16_384, None, None, None, Some(60));
    let m440 = dft_mag(&normal, 440.0, RATE);
    let m880 = dft_mag(&normal, 880.0, RATE);
    let m660 = dft_mag(&normal, 660.0, RATE);
    assert!(
        m440 > m660 * 5.0 && m880 > m660 * 5.0,
        "Normal comb should peak at integer multiples of 440 Hz: m440={m440}, m880={m880}, m660={m660}"
    );

    let inverted = render_comb(
        CombFilterSettings {
            polarity: Polarity::Inverted,
            ..base
        },
        16_384,
        None,
        None,
        None,
        Some(60),
    );
    let inv440 = dft_mag(&inverted, 440.0, RATE);
    let inv880 = dft_mag(&inverted, 880.0, RATE);
    let inv1320 = dft_mag(&inverted, 1320.0, RATE);
    assert!(
        inv440 > inv880 * 5.0 && inv1320 > inv880 * 5.0,
        "Inverted comb should peak at odd harmonics of 440 Hz (440, 1320) and notch 880 Hz: inv440={inv440}, inv880={inv880}, inv1320={inv1320}"
    );
}

#[test]
fn comb_filter_damping_stays_in_tune_flushes_subnormals_and_survives_fast_pitch_cv() {
    // 1. Damping phase-delay compensation (Claude H1): fundamental stays near 440 Hz even at damping=0.85.
    for damp_val in [0.25_f32, 0.85_f32] {
        let s = CombFilterSettings {
            frequency: Hertz::new(440.0).unwrap(),
            key_tracking: NormalizedValue::ZERO,
            polarity: Polarity::Normal,
            feedback: NormalizedValue::new(0.95).unwrap(),
            damping: NormalizedValue::new(damp_val).unwrap(),
            feedforward: NormalizedValue::ZERO,
            mix: NormalizedValue::FULL,
        };
        let audio = render_comb(s, 16_384, None, None, None, Some(60));
        // Search ±60 cents around 440 Hz in 2-cent steps.
        let mut best_cents = 0.0_f64;
        let mut best_mag = -1.0_f64;
        for step in -30..=30 {
            let cents = f64::from(step * 2);
            let f = 440.0 * (cents / 1200.0).exp2();
            let mag = dft_mag(&audio, f, RATE);
            if mag > best_mag {
                best_mag = mag;
                best_cents = cents;
            }
        }
        assert!(
            best_cents.abs() <= 6.0,
            "Damping={damp_val} drifted comb peak to {best_cents} cents (expected within ±6 cents)"
        );
    }

    // 2. Denormal flush (Claude H2): feedback=0.7 at 220 Hz settles to exact zero without subnormal stall.
    let tail_settings = CombFilterSettings {
        frequency: Hertz::new(220.0).unwrap(),
        key_tracking: NormalizedValue::ZERO,
        polarity: Polarity::Normal,
        feedback: NormalizedValue::new(0.7).unwrap(),
        damping: NormalizedValue::new(0.25).unwrap(),
        feedforward: NormalizedValue::ZERO,
        mix: NormalizedValue::FULL,
    };
    let long_tail = render_comb(tail_settings, 144_000, None, None, None, Some(60));
    assert!(
        long_tail[140_000..].iter().all(|&s| s == 0.0),
        "Comb tail must flush subnormals to exact 0.0"
    );

    // 3. Time-varying fast pitch CV at feedback=0.99, damping=0.0 (Codex H1): strictly bounded & decaying!
    let src = NodeId::new(1);
    let comb = NodeId::new(2);
    let lfo = NodeId::new(3);
    let env = NodeId::new(4);
    let amp = NodeId::new(5);
    let out = NodeId::new(6);
    let ir = GraphIr::builder()
        .node(
            src,
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            ExecutionScope::Voice,
        )
        .node(
            lfo,
            IrNodeKind::Lfo {
                restart_on_assignment: false,
                waveform: perty_engine::ir::LfoWaveform::Sine,
                rate: Hertz::new(200.0).unwrap(),
                depth: NormalizedValue::new(0.05).unwrap(),
                phase_offset: perty_engine::quantities::PhaseOffset::ZERO,
                polarity: perty_engine::ir::LfoPolarity::Bipolar,
                tempo_sync: None,
                seed: None,
            },
            ExecutionScope::Voice,
        )
        .node(
            comb,
            IrNodeKind::CombFilter {
                settings: CombFilterSettings {
                    frequency: Hertz::new(440.0).unwrap(),
                    key_tracking: NormalizedValue::ZERO,
                    polarity: Polarity::Normal,
                    feedback: NormalizedValue::new(0.99).unwrap(),
                    damping: NormalizedValue::ZERO,
                    feedforward: NormalizedValue::ZERO,
                    mix: NormalizedValue::FULL,
                },
            },
            ExecutionScope::Voice,
        )
        .node(
            env,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.5).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (src, PortId::FIRST),
            (comb, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (lfo, PortId::FIRST),
            (comb, PortId::new(1)),
            SignalDomain::Control,
        )
        .connect(
            (comb, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (env, PortId::FIRST),
            (amp, PortId::new(1)),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(common::compiled_notes(4))
        .build()
        .expect("modulated comb IR");
    let plan = compile(&ir, &RenderConfig::new(profile(128, ChannelLayout::Mono)))
        .into_plan()
        .expect("modulated comb compiles");
    let slot = plan.resolve_note(env).expect("env playable");
    let events = [OfflineEvent::new(
        SampleTime::ZERO,
        CompiledPayload::NoteOn {
            slot,
            key: MidiNote::new(60).unwrap(),
            velocity: Velocity::new(1.0).unwrap(),
        },
    )];
    let modulated = render_offline(plan, FrameCount::new(48_000), PlanPosition::ZERO, &events)
        .expect("renders");
    assert!(modulated.iter().all(|s| s.is_finite()));
    let peak = modulated.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(
        peak <= 1.05,
        "Modulated comb at feedback=0.99 must stay strictly bounded, peak={peak}"
    );
    assert!(
        rms(&modulated[40_000..48_000]) < rms(&modulated[0..4_000]) * 0.2,
        "Modulated comb tail must decay cleanly"
    );
}

#[test]
fn comb_filter_stays_bounded_at_max_feedback_and_damping_attenuates_highs() {
    let undamped = CombFilterSettings {
        frequency: Hertz::new(443.7).unwrap(),
        key_tracking: NormalizedValue::ZERO,
        polarity: Polarity::Normal,
        feedback: NormalizedValue::new(0.99).unwrap(),
        damping: NormalizedValue::ZERO,
        feedforward: NormalizedValue::ZERO,
        mix: NormalizedValue::FULL,
    };
    let audio = render_comb(undamped, 96_000, None, None, None, Some(60));
    assert!(audio.iter().all(|s| s.is_finite()));
    let peak = audio.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(
        peak <= 1.05,
        "Thiran allpass comb must never amplify above impulse unity at feedback=0.99, peak={peak}"
    );
    let early_rms = rms(&audio[0..8_000]);
    let late_rms = rms(&audio[80_000..96_000]);
    assert!(
        late_rms < early_rms * 0.1,
        "Tail must decay strictly at feedback=0.99: early={early_rms}, late={late_rms}"
    );

    let damped = render_comb(
        CombFilterSettings {
            damping: NormalizedValue::new(0.85).unwrap(),
            ..undamped
        },
        24_000,
        None,
        None,
        None,
        Some(60),
    );
    let hf_undamped = dft_mag(&audio[4_000..24_000], 443.7 * 8.0, RATE);
    let hf_damped = dft_mag(&damped[4_000..24_000], 443.7 * 8.0, RATE);
    assert!(
        hf_damped < hf_undamped * 0.25,
        "Damping should strongly attenuate high harmonics: undamped={hf_undamped}, damped={hf_damped}"
    );

    // Dry passthrough at mix = 0.0.
    let dry = render_comb(
        CombFilterSettings {
            mix: NormalizedValue::ZERO,
            ..undamped
        },
        256,
        None,
        None,
        None,
        Some(60),
    );
    assert_eq!(dry[0], 1.0);
    assert!(dry[1..].iter().all(|&s| s == 0.0));

    // Feedforward changes frequency response.
    let with_ff = render_comb(
        CombFilterSettings {
            feedforward: NormalizedValue::FULL,
            ..undamped
        },
        4_096,
        None,
        None,
        None,
        Some(60),
    );
    let diff = audio[..4_096]
        .iter()
        .zip(&with_ff)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(diff > 0.1, "Feedforward must audibly alter comb output");
}

#[test]
fn comb_filter_key_tracking_and_cv_modulate_resonance() {
    let tracked = CombFilterSettings {
        frequency: Hertz::new(220.0).unwrap(),
        key_tracking: NormalizedValue::FULL,
        polarity: Polarity::Normal,
        feedback: NormalizedValue::new(0.85).unwrap(),
        damping: NormalizedValue::new(0.2).unwrap(),
        feedforward: NormalizedValue::ZERO,
        mix: NormalizedValue::FULL,
    };
    let c4 = render_comb(tracked, 16_384, None, None, None, Some(60));
    let c5 = render_comb(tracked, 16_384, None, None, None, Some(72));
    let c4_220 = dft_mag(&c4, 220.0, RATE);
    let c5_220 = dft_mag(&c5, 220.0, RATE);
    assert!(
        c4_220 > c5_220 * 4.0,
        "Full key tracking must shift comb up one octave for C5: c4_220={c4_220}, c5_220={c5_220}"
    );

    let pitch_mod = render_comb(tracked, 8_192, Some(1.0), None, None, Some(60));
    let fb_mod = render_comb(tracked, 8_192, None, Some(0.12), None, Some(60));
    let damp_mod = render_comb(tracked, 8_192, None, None, Some(0.6), Some(60));
    for (label, other) in [
        ("pitch_cv", &pitch_mod),
        ("feedback_cv", &fb_mod),
        ("damp_cv", &damp_mod),
    ] {
        let delta = c4[..8_192]
            .iter()
            .zip(other.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(delta > 0.05, "{label} must measurably modulate comb output");
    }
}

#[test]
fn fm_synth_all_eight_algorithms_and_feedback_produce_distinct_stable_spectra() {
    let op = |ratio: f32, level: f32, sustain: f32| FmOperatorSettings {
        ratio: Ratio::new(ratio).unwrap(),
        detune: PitchCents::ZERO,
        level: NormalizedValue::new(level).unwrap(),
        waveform: FmWaveform::Sine,
        attack: Seconds::new(0.001).unwrap(),
        decay: Seconds::new(0.4).unwrap(),
        sustain: NormalizedValue::new(sustain).unwrap(),
        release: Seconds::new(0.2).unwrap(),
    };
    let base_ops = [
        op(1.0, 1.0, 0.8),
        op(2.0, 0.8, 0.7),
        op(3.0, 0.7, 0.6),
        op(5.0, 0.6, 0.5),
    ];
    let events = [(0, 60, Some(1.0))];
    let algos = [
        FmAlgorithm::Stack,
        FmAlgorithm::DualStack,
        FmAlgorithm::Tree,
        FmAlgorithm::Fan,
        FmAlgorithm::Root,
        FmAlgorithm::Branch,
        FmAlgorithm::Pair,
        FmAlgorithm::Additive,
    ];
    let mut renders = Vec::new();
    for &algorithm in &algos {
        let settings = FmSynthSettings {
            algorithm,
            feedback: NormalizedValue::new(0.3).unwrap(),
            index: Gain::new(3.0).unwrap(),
            index_velocity: NormalizedValue::ZERO,
            level: NormalizedValue::FULL,
            glide_time: Seconds::ZERO,
            ops: base_ops,
        };
        let audio = render_fm(settings, &events, 4_096, None, None, None);
        assert!(
            audio.iter().all(|s| s.is_finite()),
            "{algorithm:?} non-finite"
        );
        let energy = rms(&audio);
        assert!(
            energy > 0.05 && energy < 1.5,
            "{algorithm:?} bad RMS {energy}"
        );
        renders.push((algorithm, audio));
    }
    for i in 0..renders.len() {
        for j in (i + 1)..renders.len() {
            let max_diff = renders[i]
                .1
                .iter()
                .zip(&renders[j].1)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_diff > 0.02,
                "{:?} and {:?} produced nearly identical output ({max_diff})",
                renders[i].0,
                renders[j].0
            );
        }
    }
    let no_fb = render_fm(
        FmSynthSettings {
            algorithm: FmAlgorithm::Additive,
            feedback: NormalizedValue::ZERO,
            index: Gain::new(2.0).unwrap(),
            index_velocity: NormalizedValue::ZERO,
            level: NormalizedValue::FULL,
            glide_time: Seconds::ZERO,
            ops: base_ops,
        },
        &events,
        8_192,
        None,
        None,
        None,
    );
    let max_fb = render_fm(
        FmSynthSettings {
            algorithm: FmAlgorithm::Additive,
            feedback: NormalizedValue::FULL,
            index: Gain::new(2.0).unwrap(),
            index_velocity: NormalizedValue::ZERO,
            level: NormalizedValue::FULL,
            glide_time: Seconds::ZERO,
            ops: base_ops,
        },
        &events,
        8_192,
        None,
        None,
        None,
    );
    assert!(max_fb.iter().all(|s| s.is_finite() && s.abs() <= 1.5));
    let fb_diff = no_fb
        .iter()
        .zip(&max_fb)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        fb_diff > 0.05,
        "Op 4 self-feedback must audibly add harmonics"
    );
}

#[test]
fn fm_synth_waveforms_velocity_envelopes_and_cv_all_act() {
    let mut settings = FmSynthSettings {
        algorithm: FmAlgorithm::Stack,
        index: Gain::new(4.0).unwrap(),
        index_velocity: NormalizedValue::FULL,
        ..Default::default()
    };
    settings.ops[0].attack = Seconds::new(0.001).unwrap();
    settings.ops[0].release = Seconds::new(0.02).unwrap();
    settings.ops[1].attack = Seconds::new(0.001).unwrap();
    settings.ops[1].release = Seconds::new(0.02).unwrap();

    let soft = [(0, 60, Some(0.2))];
    let hard = [(0, 60, Some(1.0))];
    let audio_soft = render_fm(settings, &soft, 4_096, None, None, None);
    let audio_hard = render_fm(settings, &hard, 4_096, None, None, None);
    let fund = 261.6256;
    let ratio_soft =
        dft_mag(&audio_soft, fund * 3.0, RATE) / dft_mag(&audio_soft, fund, RATE).max(1e-6);
    let ratio_hard =
        dft_mag(&audio_hard, fund * 3.0, RATE) / dft_mag(&audio_hard, fund, RATE).max(1e-6);
    assert!(
        ratio_hard > ratio_soft * 1.5,
        "index_velocity should brighten hard notes: soft={ratio_soft}, hard={ratio_hard}"
    );

    let mut tri = settings;
    tri.ops[0].waveform = FmWaveform::Triangle;
    let audio_tri = render_fm(tri, &hard, 4_096, None, None, None);
    let tri_diff = audio_hard
        .iter()
        .zip(&audio_tri)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(tri_diff > 0.05, "Triangle waveform must differ from Sine");

    let gated = [(0, 60, Some(1.0)), (2_048, 60, None)];
    let audio_gated = render_fm(settings, &gated, 8_192, None, None, None);
    assert!(rms(&audio_gated[512..1_536]) > 0.1);
    assert!(
        rms(&audio_gated[6_000..8_192]) < 1e-4,
        "FM operators must decay to silence after release"
    );

    let pitch_mod = render_fm(settings, &hard, 4_096, Some(0.5), None, None);
    let index_mod = render_fm(settings, &hard, 4_096, None, Some(0.5), None);
    let fb_mod = render_fm(settings, &hard, 4_096, None, None, Some(0.6));
    for (label, other) in [
        ("pitch_cv", &pitch_mod),
        ("index_cv", &index_mod),
        ("feedback_cv", &fb_mod),
    ] {
        let delta = audio_hard
            .iter()
            .zip(other.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(delta > 0.02, "{label} must measurably modulate FM synth");
    }
}

#[test]
fn fm_synth_topologies_envelope_frame_timing_and_duration_overflow_are_exact() {
    // 1. All 8 topology definitions satisfy carrier mask/count and descending edge bounds.
    for alg in [
        FmAlgorithm::Stack,
        FmAlgorithm::DualStack,
        FmAlgorithm::Tree,
        FmAlgorithm::Fan,
        FmAlgorithm::Root,
        FmAlgorithm::Branch,
        FmAlgorithm::Pair,
        FmAlgorithm::Additive,
    ] {
        let topo = alg.topology();
        assert_eq!(topo.carrier_count as u32, topo.carriers_mask.count_ones());
        assert!(topo.carrier_count >= 1 && topo.carrier_count <= 4);
        assert_eq!(topo.carriers_mask & !0b1111, 0);
        for &(src, dst) in topo.mod_edges {
            assert!(
                src < 4 && dst < 4 && src > dst,
                "bad edge ({src},{dst}) on {alg:?}"
            );
        }
    }

    // 2. Exact envelope progression (Codex M1): 4-frame attack starts at 0.0 on frame 0.
    let mut exact = FmSynthSettings {
        algorithm: FmAlgorithm::Additive,
        feedback: NormalizedValue::ZERO,
        index: Gain::new(0.0).unwrap(),
        index_velocity: NormalizedValue::ZERO,
        level: NormalizedValue::FULL,
        glide_time: Seconds::ZERO,
        ..Default::default()
    };
    for op in &mut exact.ops {
        op.level = NormalizedValue::ZERO;
    }
    exact.ops[0] = FmOperatorSettings {
        ratio: Ratio::new(1.0).unwrap(),
        detune: PitchCents::ZERO,
        level: NormalizedValue::FULL,
        waveform: FmWaveform::Sine,
        attack: Seconds::new(4.0 / 48_000.0).unwrap(),
        decay: Seconds::ZERO,
        sustain: NormalizedValue::FULL,
        release: Seconds::ZERO,
    };
    let audio = render_fm(exact, &[(0, 69, Some(1.0))], 16, None, None, None);
    // Frame 0 of attack has envelope level 0.0, frames 1..=3 ramp linearly (0.25, 0.5, 0.75).
    assert_eq!(
        audio[0], 0.0,
        "frame 0 of a multi-frame attack must start at 0.0"
    );
    assert!(audio[1].abs() > 0.0 && audio[4].abs() > audio[1].abs());

    // 3. Overflowing envelope duration (> u32::MAX frames at 48 kHz) is refused at compile time (Codex M2).
    let mut overflow = FmSynthSettings::default();
    overflow.ops[0].attack = Seconds::new(100_000.0).unwrap();
    let fm = NodeId::new(1);
    let out = NodeId::new(2);
    let ir = GraphIr::builder()
        .node(
            fm,
            IrNodeKind::FmSynth { settings: overflow },
            ExecutionScope::Voice,
        )
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (fm, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Voice, common::twelve_tet())
        .build()
        .expect("IR builds");
    assert!(
        compile(&ir, &RenderConfig::new(profile(128, ChannelLayout::Mono)))
            .into_plan()
            .is_err(),
        "overflowing FM operator envelope duration must be refused at prepare time"
    );

    // 4. Retriggering during active release keeps continuous phase without a click jump (Claude L1).
    let mut retrigger = FmSynthSettings {
        algorithm: FmAlgorithm::Additive,
        feedback: NormalizedValue::ZERO,
        index: Gain::new(0.0).unwrap(),
        index_velocity: NormalizedValue::ZERO,
        level: NormalizedValue::FULL,
        glide_time: Seconds::ZERO,
        ..Default::default()
    };
    for op in &mut retrigger.ops {
        op.level = NormalizedValue::ZERO;
    }
    retrigger.ops[0] = FmOperatorSettings {
        ratio: Ratio::new(1.0).unwrap(),
        detune: PitchCents::ZERO,
        level: NormalizedValue::FULL,
        waveform: FmWaveform::Sine,
        attack: Seconds::ZERO,
        decay: Seconds::ZERO,
        sustain: NormalizedValue::FULL,
        release: Seconds::new(0.2).unwrap(),
    };
    let events = [(0, 69, Some(1.0)), (500, 69, None), (700, 69, Some(1.0))];
    let retriggered = render_fm(retrigger, &events, 1_024, None, None, None);
    // Max adjacent-sample step around frame 700 must remain small (no hard phase reset jump).
    let max_step = retriggered[695..705]
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_step < 0.15,
        "Retriggering FM synth during release should not jump phase, max_step={max_step}"
    );
}
