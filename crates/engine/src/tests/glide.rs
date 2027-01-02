//! Stage 7 (ADR-0104): per-sample log2-frequency pitch glide (portamento) tests.
//!
//! Covers:
//! - `PitchGlideState` law (first-note snap, log2-frequency exponential time constant,
//!   exact settling, `SNAP` fast path, `ControlIndex::RESET`, extreme glide durations).
//! - Per-oscillator `glide_time` on all 8 executable oscillator kinds plus bit-for-bit
//!   partition invariance (`SOUND-INV-001`) across `37`, `64`, `256`, `512`-frame blocks.
//! - Instrument/scope glide inheritance (`GraphIrBuilder::tuning_with_glide`) and
//!   per-oscillator precedence (`osc.glide_time > 0.0` overrides scope glide).
//! - Scope glide inheritance on non-oscillator pitched voice nodes (`PadSynth`,
//!   `AmFormant`, `VocalTract`, `Fof`, `VoiceSynth`, `RingMod`, `Sampler`).

use crate::compile::{RenderConfig, compile};
use crate::controller::BipolarValue;
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain, StealingPolicy,
};
use crate::node::kernels::{
    ControlIndex, InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, SAMPLER_PITCH,
    SAMPLER_TRIGGER, TimedControl,
};
use crate::plan::CompiledPlan;
use crate::profile::HostProfile;
use crate::publish::PublicationArbiter;
use crate::quantities::{
    Amplitude, Cents, ChannelLayout, EventCount, Gain, HeldNoteCount, Hertz, MidiNote,
    Milliseconds, NormalizedValue, ParameterValue, PitchCents, SampleRate, Seconds, Semitones,
    Velocity,
};
use crate::render::AudioBlockMut;
use crate::sample::{
    LoopRegion, PitchTracking, PlayDirection, PlaybackRegion, PreparedSample, SampleFrame,
    SampleMap, SampleMapRef, SampleRef, SampleZone, SamplerPlayMode,
};
use crate::schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent};
use crate::stream::StreamControl;
use crate::time::{
    FrameCount, PlanPosition, QUANTUM_FRAMES, QuantumOffset, QuantumTimeline, SampleTime,
    StreamAnchor,
};
use crate::tuning::PreparedTuning;
use crate::voice::{
    AdditiveOscSettings, AmFormantSettings, AntiAliasMode, EnvelopeShaping, FmMode, FofSettings,
    FractalOscSettings, GrainSource, GrainWindow, GranularOscSettings, MathAlgo,
    MathOscillatorSettings, OscillatorSettings, OscillatorUnisonCount, PadSynthSettings,
    PitchGlideState, PreparedPitchGlide, RingModSettings, SidClock, SidFrequencyMask,
    SidFrequencyRegister, SidModel, SidOscillatorSettings, SidPulseWidthRegister, SidQuality,
    SidSeed, SidSequenceLength, SidSequenceRate, SidWaveformMask, SubOscOctave, SubOscWaveform,
    SubOscillatorSettings, VocalTractSettings, VoiceNoiseSeed, VoiceSynthSettings, Waveform,
};

const GEN: NodeId = NodeId::new(1);
const ENV: NodeId = NodeId::new(2);
const AMP: NodeId = NodeId::new(3);
const OUT: NodeId = NodeId::new(4);
const CARRIER_IN: NodeId = NodeId::new(5);

const RATE: f32 = 48_000.0;
const Q: u64 = QUANTUM_FRAMES as u64;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(RATE).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Mono,
    )
    .unwrap()
}

fn voice_declarations() -> PlanDeclarations {
    PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(1),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(1),
        stealing: StealingPolicy::None,
        ..PlanDeclarations::default()
    }
}

fn compile_voice_graph(kind: IrNodeKind, scope_glide: Seconds) -> CompiledPlan {
    let mut builder = GraphIr::builder()
        .node(GEN, kind, ExecutionScope::Voice)
        .node(
            ENV,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.001).unwrap(),
                decay: Seconds::new(0.001).unwrap(),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.001).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (GEN, PortId::FIRST),
            (AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENV, PortId::FIRST),
            (AMP, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMP, PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning_with_glide(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
            scope_glide,
        )
        .declaring(voice_declarations());

    if matches!(kind, IrNodeKind::RingMod { .. }) {
        builder = builder
            .node(
                CARRIER_IN,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Voice,
            )
            .connect(
                (CARRIER_IN, PortId::FIRST),
                (GEN, PortId::FIRST),
                SignalDomain::Audio,
            );
    }

    let ir = builder.build().unwrap();
    compile(&ir, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap()
}

fn render_two_notes(
    plan: &CompiledPlan,
    note_node: NodeId,
    block_size: usize,
    total_frames: usize,
) -> Vec<f32> {
    // Note 1: MIDI 60 at frame 0, released at 6*Q (384 frames); 1 ms release = 48 frames,
    // so voice 0 is idle before Note 2 arrives at 12*Q (768 frames) and reuses voice 0.
    let slot = plan.resolve_note(note_node).expect("playable note target");
    let note1_on = 0_u64;
    let note1_off = 6 * Q;
    let note2_on = 12 * Q;
    let note2_off = (total_frames as u64).saturating_sub(2 * Q);

    let events = vec![
        PlanEvent::new(
            PlanPosition::new(note1_on),
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(60).unwrap(),
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(note1_off),
            CompiledPayload::NoteOff {
                slot,
                key: MidiNote::new(60).unwrap(),
            },
        ),
        PlanEvent::new(
            PlanPosition::new(note2_on),
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(72).unwrap(),
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(note2_off),
            CompiledPayload::NoteOff {
                slot,
                key: MidiNote::new(72).unwrap(),
            },
        ),
    ];

    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let stream = AdmittedCompiledStream::admit(plan, &events).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();

    let mut out = Vec::with_capacity(total_frames);
    let mut done = 0_usize;
    while done < total_frames {
        let len = block_size.min(total_frames - done);
        let mut samples = vec![0.0_f32; len];
        let output = AudioBlockMut::new(&mut samples, len, ChannelLayout::Mono).unwrap();
        scheduler
            .render(&mut renderer, &mut arbiter, output)
            .unwrap();
        out.extend_from_slice(&samples);
        done += len;
    }
    out
}

fn default_osc(glide_time: Seconds) -> OscillatorSettings {
    OscillatorSettings {
        waveform: Waveform::Sawtooth,
        frequency: Hertz::A4,
        detune: PitchCents::ZERO,
        octave: Semitones::ZERO,
        pulse_width: NormalizedValue::new(0.5).unwrap(),
        level: Gain::UNITY,
        phase: NormalizedValue::ZERO,
        fm_mode: FmMode::Exponential,
        fm_amount: BipolarValue::ZERO,
        unison_voices: OscillatorUnisonCount::ONE,
        unison_detune: PitchCents::ZERO,
        unison_spread: NormalizedValue::ZERO,
        unison_phase_random: NormalizedValue::ZERO,
        cross_mod_amount: NormalizedValue::ZERO,
        anti_alias: AntiAliasMode::PolyBlep,
        glide_time,
        seed: VoiceNoiseSeed::from_identity(1),
    }
}

fn default_sub(glide_time: Seconds) -> SubOscillatorSettings {
    SubOscillatorSettings {
        waveform: SubOscWaveform::Sine,
        octave: SubOscOctave::MinusOne,
        level: Gain::UNITY,
        glide_time,
    }
}

fn default_additive(glide_time: Seconds) -> AdditiveOscSettings {
    AdditiveOscSettings {
        tilt: NormalizedValue::new(0.5).unwrap(),
        odd_even: NormalizedValue::new(0.5).unwrap(),
        brightness: NormalizedValue::new(0.5).unwrap(),
        stretch: NormalizedValue::ZERO,
        randomize: NormalizedValue::ZERO,
        level: NormalizedValue::FULL,
        glide_time,
    }
}

fn default_fractal(glide_time: Seconds) -> FractalOscSettings {
    FractalOscSettings {
        roughness: NormalizedValue::new(0.5).unwrap(),
        spacing: NormalizedValue::new(0.2).unwrap(),
        dispersion: NormalizedValue::ZERO,
        spread: NormalizedValue::ZERO,
        level: NormalizedValue::FULL,
        glide_time,
    }
}

fn default_granular(glide_time: Seconds) -> GranularOscSettings {
    GranularOscSettings {
        grain_size: Milliseconds::new(20.0).unwrap(),
        density: NormalizedValue::new(0.6).unwrap(),
        position: NormalizedValue::new(0.2).unwrap(),
        pos_spread: NormalizedValue::ZERO,
        pitch_spread: NormalizedValue::ZERO,
        pan_spread: NormalizedValue::ZERO,
        freeze: false,
        window: GrainWindow::Hann,
        source: crate::voice::GrainSourceKind::Waveform(GrainSource::Sine),
        level: Gain::UNITY,
        glide_time,
        pitch_tracking: true,
        direction: crate::voice::PlayDirection::Forward,
        scan_rate: Gain::UNITY,
    }
}

fn default_math(glide_time: Seconds) -> MathOscillatorSettings {
    MathOscillatorSettings {
        algorithm: MathAlgo::SineFM,
        frequency: Hertz::A4,
        param_a: NormalizedValue::new(0.3).unwrap(),
        param_b: NormalizedValue::new(0.2).unwrap(),
        param_c: NormalizedValue::ZERO,
        level: Gain::UNITY,
        glide_time,
    }
}

fn default_sid(glide_time: Seconds) -> SidOscillatorSettings {
    SidOscillatorSettings {
        noise_seed: SidSeed::DEFAULT,
        triangle: false,
        sawtooth: true,
        pulse: false,
        noise: false,
        freq_reg: SidFrequencyRegister::DEFAULT,
        track_pitch: true,
        pw_reg: SidPulseWidthRegister::DEFAULT,
        test: false,
        ring_mod: false,
        hard_sync: false,
        model: SidModel::Mos8580,
        clock: SidClock::Pal,
        quality: SidQuality::Fast,
        dc_block: false,
        level: Gain::UNITY,
        glide_time,
        seq_len: SidSequenceLength::DEFAULT,
        seq_rate: SidSequenceRate::DEFAULT,
        seq_loop: false,
        waveform_steps: [SidWaveformMask::DEFAULT; 16],
        seq_freq_mask: SidFrequencyMask::DEFAULT,
        frequency_steps: [SidFrequencyRegister::DEFAULT; 16],
    }
}

#[test]
fn pitch_glide_state_snaps_on_first_note_moves_exponentially_in_log2_and_settles() {
    assert!(Seconds::new(-0.1).is_err());
    assert!(Seconds::new(f32::NAN).is_err());

    let f1 = Hertz::new(261.625_55).unwrap();
    let f2 = Hertz::new(523.251_1).unwrap();
    let f3 = Hertz::new(391.995_42).unwrap();
    let tau_s = 0.1_f64;
    let decay = (-1.0 / (tau_s * f64::from(RATE))).exp();
    let glide = PreparedPitchGlide::try_from_decay(decay).unwrap();
    assert!(PreparedPitchGlide::try_from_decay(-0.1).is_none());
    assert!(PreparedPitchGlide::try_from_decay(1.1).is_none());
    assert!(PreparedPitchGlide::try_from_decay(f64::NAN).is_none());

    let mut state = PitchGlideState::default();
    assert!(!state.is_initialized());
    assert_eq!(state.next_sample(Hertz::ZERO, glide), Hertz::ZERO);

    // First note snaps immediately.
    state.set_target(f1, glide);
    assert!(state.is_initialized());
    assert!(!state.is_gliding(glide));
    assert_eq!(state.next_sample(f1, glide), f1);

    // Second note +1 octave glides monotonically in log2-frequency space.
    state.set_target(f2, glide);
    assert!(state.is_gliding(glide));
    let mut prev = f1.as_f32();
    let tau_samples = (tau_s * f64::from(RATE)).round() as usize;
    let mut at_tau = 0.0_f32;
    for n in 1..=tau_samples {
        let cur = state.next_sample(f2, glide).as_f32();
        assert!(cur.is_finite() && cur >= prev && cur <= f2.as_f32());
        prev = cur;
        if n == tau_samples {
            at_tau = cur;
        }
    }
    let progress_octaves = (f64::from(at_tau) / f64::from(f1.as_f32())).log2();
    let expected = 1.0 - (-1.0_f64).exp();
    assert!(
        (progress_octaves - expected).abs() < 1e-3,
        "at t = tau, expected log2 progress ~{expected:.5}, got {progress_octaves:.5}"
    );

    // Mid-glide retargeting preserves instantaneous frequency continuously.
    let before_retarget = state.current_hz(f2, glide).as_f32();
    state.set_target(f3, glide);
    let after_retarget = state.next_sample(f3, glide).as_f32();
    assert!(
        (after_retarget - before_retarget).abs() < 1.0,
        "mid-glide retarget jumped from {before_retarget} to {after_retarget}"
    );

    // After ~30 time constants, smoother settles cleanly to exact target.
    for _ in 0..(30 * tau_samples) {
        let _ = state.next_sample(f3, glide);
    }
    assert!(!state.is_gliding(glide));
    assert_eq!(state.next_sample(f3, glide), f3);

    // Long glide (2.0 s at 48 kHz — register upper endpoint) must also settle to
    // exact target_hz without f64 ULP stagnation.
    let long_tau_samples = (2.0_f64 * f64::from(RATE)).round() as usize;
    let long_glide =
        PreparedPitchGlide::try_from_decay((-1.0 / (long_tau_samples as f64)).exp()).unwrap();
    let mut long_state = PitchGlideState::default();
    long_state.set_target(f1, long_glide);
    long_state.set_target(f2, long_glide);
    assert!(long_state.is_gliding(long_glide));
    for _ in 0..(27 * long_tau_samples) {
        let _ = long_state.next_sample(f2, long_glide);
    }
    assert!(
        !long_state.is_gliding(long_glide),
        "2.0 s glide must settle below 1e-11 without f64 ULP stall"
    );
    assert_eq!(long_state.next_sample(f2, long_glide), f2);

    // SNAP fast path returns fallback bit-identically with zero work.
    let mut snap_state = PitchGlideState::default();
    snap_state.set_target(f1, PreparedPitchGlide::SNAP);
    snap_state.set_target(f2, PreparedPitchGlide::SNAP);
    assert!(!snap_state.is_gliding(PreparedPitchGlide::SNAP));
    assert_eq!(snap_state.next_sample(f2, PreparedPitchGlide::SNAP), f2);

    // Extreme finite durations (`f32::MIN_POSITIVE` and `f32::MAX`) remain finite & NaN-free.
    for seconds in [f32::MIN_POSITIVE, f32::MAX] {
        let tau = f64::from(seconds) * f64::from(RATE);
        let d = if tau.is_finite() && tau > 0.0 {
            (-1.0 / tau).exp().clamp(0.0, 1.0)
        } else {
            1.0
        };
        let g = PreparedPitchGlide::try_from_decay(d).unwrap();
        let mut s = PitchGlideState::default();
        s.set_target(f1, g);
        s.set_target(f2, g);
        for _ in 0..16 {
            let hz = s.next_sample(f2, g).as_f32();
            assert!(hz.is_finite() && hz > 0.0, "non-finite hz for {seconds}");
        }
    }
}

#[test]
fn all_oscillator_kinds_glide_and_are_partition_invariant() {
    let glide_on = Seconds::new(0.1).unwrap();
    let wavetable = |glide_time| IrNodeKind::Wavetable {
        settings: crate::voice::WavetableSettings {
            source: crate::voice::WavetableSource::Bank(crate::voice::WavetableSelect::Basic),
            position: NormalizedValue::ZERO,
            warp_mode: crate::voice::WavetableWarp::None,
            warp_amount: NormalizedValue::ZERO,
            detune: PitchCents::new(0.0).unwrap(),
            octave: crate::quantities::Octaves::ZERO,
            level: Gain::new(1.0).unwrap(),
            glide_time,
        },
    };
    let cases: [(&str, IrNodeKind, IrNodeKind); 8] = [
        ("Wavetable", wavetable(Seconds::ZERO), wavetable(glide_on)),
        (
            "Oscillator",
            IrNodeKind::Oscillator {
                settings: default_osc(Seconds::ZERO),
            },
            IrNodeKind::Oscillator {
                settings: default_osc(glide_on),
            },
        ),
        (
            "SubOscillator",
            IrNodeKind::SubOscillator {
                settings: default_sub(Seconds::ZERO),
            },
            IrNodeKind::SubOscillator {
                settings: default_sub(glide_on),
            },
        ),
        (
            "AdditiveOsc",
            IrNodeKind::AdditiveOsc {
                settings: default_additive(Seconds::ZERO),
            },
            IrNodeKind::AdditiveOsc {
                settings: default_additive(glide_on),
            },
        ),
        (
            "FractalOsc",
            IrNodeKind::FractalOsc {
                settings: default_fractal(Seconds::ZERO),
            },
            IrNodeKind::FractalOsc {
                settings: default_fractal(glide_on),
            },
        ),
        (
            "GranularOsc",
            IrNodeKind::GranularOsc {
                settings: default_granular(Seconds::ZERO),
            },
            IrNodeKind::GranularOsc {
                settings: default_granular(glide_on),
            },
        ),
        (
            "MathOscillator",
            IrNodeKind::MathOscillator {
                settings: default_math(Seconds::ZERO),
            },
            IrNodeKind::MathOscillator {
                settings: default_math(glide_on),
            },
        ),
        (
            "SidOscillator",
            IrNodeKind::SidOscillator {
                settings: default_sid(Seconds::ZERO),
            },
            IrNodeKind::SidOscillator {
                settings: default_sid(glide_on),
            },
        ),
    ];

    let total_frames = 4096_usize;
    let note1_end = (6 * Q) as usize;
    let note2_start = (14 * Q) as usize;

    for (name, dry_kind, wet_kind) in cases {
        let dry_plan = compile_voice_graph(dry_kind, Seconds::ZERO);
        let wet_plan = compile_voice_graph(wet_kind, Seconds::ZERO);

        let dry = render_two_notes(&dry_plan, ENV, 256, total_frames);
        let wet_256 = render_two_notes(&wet_plan, ENV, 256, total_frames);

        assert!(
            wet_256.iter().all(|s| s.is_finite()),
            "{name}: non-finite sample"
        );
        // First note must snap bit-for-bit identically to zero glide.
        assert_eq!(
            &dry[..note1_end],
            &wet_256[..note1_end],
            "{name}: first note should snap identically to glide_time == 0"
        );
        // Second note must diverge audibly during the glide window.
        let max_diff = dry[note2_start..]
            .iter()
            .zip(&wet_256[note2_start..])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff > 1e-3,
            "{name}: expected audible glide divergence on Note 2, max_diff = {max_diff}"
        );

        // SOUND-INV-001: bit-for-bit partition invariance across host block sizes.
        for block_size in [37_usize, 64, 512] {
            let wet_other = render_two_notes(&wet_plan, ENV, block_size, total_frames);
            assert_eq!(
                wet_256, wet_other,
                "{name}: glide output must be partition-invariant at block size {block_size}"
            );
        }
    }
}

#[test]
fn scope_glide_inheritance_and_per_oscillator_override() {
    let total_frames = 4096_usize;
    let scope_glide = Seconds::new(0.1).unwrap();
    let osc_override = Seconds::new(0.04).unwrap();

    // 1. Oscillator with `glide_time == 0` inherits `scope_glide` bit-identically.
    let from_scope = compile_voice_graph(
        IrNodeKind::Oscillator {
            settings: default_osc(Seconds::ZERO),
        },
        scope_glide,
    );
    let from_osc = compile_voice_graph(
        IrNodeKind::Oscillator {
            settings: default_osc(scope_glide),
        },
        Seconds::ZERO,
    );
    assert_eq!(
        render_two_notes(&from_scope, ENV, 256, total_frames),
        render_two_notes(&from_osc, ENV, 256, total_frames),
        "oscillator with glide_time == 0 must inherit scope glide bit-identically"
    );

    // 2. Oscillator with `glide_time > 0` overrides a different `scope_glide`.
    let overridden = compile_voice_graph(
        IrNodeKind::Oscillator {
            settings: default_osc(osc_override),
        },
        Seconds::new(0.4).unwrap(),
    );
    let direct_override = compile_voice_graph(
        IrNodeKind::Oscillator {
            settings: default_osc(osc_override),
        },
        Seconds::ZERO,
    );
    let overridden_audio = render_two_notes(&overridden, ENV, 256, total_frames);
    let direct_audio = render_two_notes(&direct_override, ENV, 256, total_frames);
    assert_eq!(
        overridden_audio, direct_audio,
        "positive per-oscillator glide_time must override scope glide"
    );
    assert_ne!(
        overridden_audio,
        render_two_notes(&from_scope, ENV, 256, total_frames),
        "override glide must differ from scope glide"
    );
}

#[test]
fn non_oscillator_pitched_voice_nodes_inherit_scope_glide() {
    let glide_on = Seconds::new(0.1).unwrap();
    let total_frames = 4096_usize;
    let note1_end = (6 * Q) as usize;
    let note2_start = (14 * Q) as usize;

    let kinds: [(&str, IrNodeKind); 6] = [
        (
            "PadSynth",
            IrNodeKind::PadSynth {
                settings: PadSynthSettings {
                    base_freq: Hertz::new(261.625_55).unwrap(),
                    bandwidth: NormalizedValue::new(0.4).unwrap(),
                    tilt: NormalizedValue::new(0.5).unwrap(),
                    detune: NormalizedValue::new(0.2).unwrap(),
                    level: NormalizedValue::FULL,
                },
            },
        ),
        (
            "AmFormant",
            IrNodeKind::AmFormant {
                settings: AmFormantSettings {
                    vowel: NormalizedValue::new(0.3).unwrap(),
                    carrier_ratio: crate::quantities::Ratio::new(1.0).unwrap(),
                    depth: NormalizedValue::new(0.8).unwrap(),
                    level: NormalizedValue::FULL,
                },
            },
        ),
        (
            "VocalTract",
            IrNodeKind::VocalTract {
                settings: VocalTractSettings {
                    tongue: NormalizedValue::new(0.5).unwrap(),
                    constriction: NormalizedValue::new(0.3).unwrap(),
                    lips: NormalizedValue::new(0.5).unwrap(),
                    length: NormalizedValue::new(0.5).unwrap(),
                    nasality: NormalizedValue::ZERO,
                    breathiness: NormalizedValue::ZERO,
                    level: NormalizedValue::FULL,
                },
            },
        ),
        (
            "Fof",
            IrNodeKind::Fof {
                settings: FofSettings {
                    vowel: NormalizedValue::new(0.3).unwrap(),
                    formant_shift: NormalizedValue::new(0.5).unwrap(),
                    skirt: NormalizedValue::new(0.3).unwrap(),
                    bandwidth: NormalizedValue::new(0.5).unwrap(),
                    breathiness: NormalizedValue::ZERO,
                    vibrato_rate: Hertz::new(5.0).unwrap(),
                    vibrato_depth: PitchCents::ZERO,
                    unison_voices: crate::voice::StepCount::new(1),
                    unison_detune: PitchCents::ZERO,
                    unison_spread: NormalizedValue::ZERO,
                    level: NormalizedValue::FULL,
                },
            },
        ),
        (
            "VoiceSynth",
            IrNodeKind::VoiceSynth {
                settings: VoiceSynthSettings {
                    vowel: NormalizedValue::new(0.3).unwrap(),
                    formant_shift: NormalizedValue::new(0.5).unwrap(),
                    breathiness: NormalizedValue::ZERO,
                    open_quotient: NormalizedValue::new(0.5).unwrap(),
                    tilt: NormalizedValue::new(0.2).unwrap(),
                    vibrato_rate: Hertz::new(5.0).unwrap(),
                    vibrato_depth: PitchCents::ZERO,
                    unison_voices: crate::voice::StepCount::new(1),
                    unison_detune: PitchCents::ZERO,
                    unison_spread: NormalizedValue::ZERO,
                    level: NormalizedValue::FULL,
                },
            },
        ),
        (
            "RingMod",
            IrNodeKind::RingMod {
                settings: RingModSettings {
                    carrier_freq: Hertz::A4,
                    carrier_wave: Waveform::Sine,
                    mix: NormalizedValue::FULL,
                    freq_ratio: crate::quantities::Ratio::new(1.0).unwrap(),
                    key_track: NormalizedValue::FULL,
                },
            },
        ),
    ];

    for (name, kind) in kinds {
        let dry_plan = compile_voice_graph(kind, Seconds::ZERO);
        let wet_plan = compile_voice_graph(kind, glide_on);
        let dry = render_two_notes(&dry_plan, ENV, 256, total_frames);
        let wet = render_two_notes(&wet_plan, ENV, 256, total_frames);
        assert!(wet.iter().all(|s| s.is_finite()), "{name}: non-finite");
        assert_eq!(
            &dry[..note1_end],
            &wet[..note1_end],
            "{name}: first note must snap"
        );
        let max_diff = dry[note2_start..]
            .iter()
            .zip(&wet[note2_start..])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff > 1e-3,
            "{name}: expected scope glide divergence on Note 2, max_diff = {max_diff}"
        );
        for block_size in [37_usize, 64, 512] {
            assert_eq!(
                wet,
                render_two_notes(&wet_plan, ENV, block_size, total_frames),
                "{name}: scope glide must be partition-invariant at block size {block_size}"
            );
        }
    }

    // Also verify Sampler inheriting scope glide.
    let pcm: Vec<f32> = (0..4096)
        .map(|i| ((i as f32) * std::f32::consts::TAU * 440.0 / RATE).sin())
        .collect();
    let sample =
        PreparedSample::prepare(pcm, ChannelLayout::Mono, SampleRate::new(RATE).unwrap()).unwrap();
    let playback_region = PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(4096)).unwrap();
    let loop_region =
        LoopRegion::new(SampleFrame::new(0), SampleFrame::new(4096), playback_region).unwrap();
    let zone = SampleZone::new(
        SampleRef::new(0),
        MidiNote::new(60).unwrap(),
        playback_region,
    )
    .looping(loop_region);
    let map = SampleMap::new(vec![zone]);

    let build_sampler = |scope_glide: Seconds| {
        let ir = GraphIr::builder()
            .sample(sample.clone())
            .sample_map(map.clone())
            .node(
                GEN,
                IrNodeKind::Sampler {
                    map: SampleMapRef::new(0),
                    level: crate::quantities::Gain::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::ZERO,
                    play_mode: SamplerPlayMode::Loop,
                    direction: PlayDirection::Forward,
                    pitch_tracking: PitchTracking::Follow,
                    fine_tune: Cents::ZERO,
                },
                ExecutionScope::Voice,
            )
            .node(
                ENV,
                IrNodeKind::Envelope {
                    attack: Seconds::new(0.001).unwrap(),
                    decay: Seconds::new(0.001).unwrap(),
                    sustain: NormalizedValue::FULL,
                    release: Seconds::new(0.001).unwrap(),
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (GEN, PortId::FIRST),
                (AMP, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (ENV, PortId::FIRST),
                (AMP, crate::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMP, PortId::FIRST),
                (OUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning_with_glide(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
                scope_glide,
            )
            .declaring(voice_declarations())
            .build()
            .unwrap();
        compile(&ir, &RenderConfig::new(profile()))
            .into_plan()
            .unwrap()
    };

    let dry_sampler_plan = build_sampler(Seconds::ZERO);
    let wet_sampler_plan = build_sampler(glide_on);
    let dry_sampler = render_two_notes(&dry_sampler_plan, ENV, 256, total_frames);
    let wet_sampler = render_two_notes(&wet_sampler_plan, ENV, 256, total_frames);
    assert!(wet_sampler.iter().all(|s| s.is_finite()));
    assert_eq!(&dry_sampler[..note1_end], &wet_sampler[..note1_end]);
    let max_diff = dry_sampler[note2_start..]
        .iter()
        .zip(&wet_sampler[note2_start..])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_diff > 1e-3,
        "Sampler: expected scope glide divergence on Note 2, max_diff = {max_diff}"
    );
    for block_size in [37_usize, 64, 512] {
        assert_eq!(
            wet_sampler,
            render_two_notes(&wet_sampler_plan, ENV, block_size, total_frames),
            "Sampler: scope glide must be partition-invariant at block size {block_size}"
        );
    }

    // Also verify NoteSampler inheriting scope glide.
    let build_note_sampler = |scope_glide: Seconds| {
        let ir = GraphIr::builder()
            .sample(sample.clone())
            .sample_map(map.clone())
            .node(
                GEN,
                IrNodeKind::NoteSampler {
                    map: SampleMapRef::new(0),
                    level: crate::quantities::Gain::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::ZERO,
                    play_mode: SamplerPlayMode::Loop,
                    direction: PlayDirection::Forward,
                    pitch_tracking: PitchTracking::Follow,
                    fine_tune: Cents::ZERO,
                },
                ExecutionScope::Voice,
            )
            .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (GEN, PortId::FIRST),
                (OUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning_with_glide(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
                scope_glide,
            )
            .declaring(voice_declarations())
            .build()
            .unwrap();
        compile(&ir, &RenderConfig::new(profile()))
            .into_plan()
            .unwrap()
    };

    let dry_note_sampler_plan = build_note_sampler(Seconds::ZERO);
    let wet_note_sampler_plan = build_note_sampler(glide_on);
    let dry_note_sampler = render_two_notes(&dry_note_sampler_plan, GEN, 256, total_frames);
    let wet_note_sampler = render_two_notes(&wet_note_sampler_plan, GEN, 256, total_frames);
    assert!(wet_note_sampler.iter().all(|s| s.is_finite()));
    assert_eq!(
        &dry_note_sampler[..note1_end],
        &wet_note_sampler[..note1_end]
    );
    let max_diff = dry_note_sampler[note2_start..]
        .iter()
        .zip(&wet_note_sampler[note2_start..])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_diff > 1e-3,
        "NoteSampler: expected scope glide divergence on Note 2, max_diff = {max_diff}"
    );
    for block_size in [37_usize, 64, 512] {
        assert_eq!(
            wet_note_sampler,
            render_two_notes(&wet_note_sampler_plan, GEN, block_size, total_frames),
            "NoteSampler: scope glide must be partition-invariant at block size {block_size}"
        );
    }
}

#[test]
fn sid_glide_matches_snap_on_non_positive_pitch() {
    let rate = SampleRate::new(RATE).unwrap();
    let settings = default_sid(Seconds::new(0.1).unwrap());
    let decay = (-1.0 / (0.1_f64 * f64::from(RATE))).exp();
    let prepared_snap = PreparedNode::SidOscillator {
        settings: default_sid(Seconds::ZERO),
        rate,
        glide: PreparedPitchGlide::SNAP,
    };
    let prepared_glide = PreparedNode::SidOscillator {
        settings,
        rate,
        glide: PreparedPitchGlide::try_from_decay(decay).unwrap(),
    };
    let run_seq = |prepared: &PreparedNode| {
        let mut state = NodeState::initial(prepared);
        let run = |state: &mut NodeState, controls: &[TimedControl]| {
            let mut out = [0.0_f32; QUANTUM_FRAMES as usize];
            let mut io = NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                sampler_maps: crate::sample::prepared::SamplerMapResources::default(),
                out: &mut out,
                channels: ChannelLayout::Mono,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                timeline: QuantumTimeline::linear(None),
                controls,
                slots: &[],
                samples: &[],
                scripts: crate::script::ScriptResources::default(),
                history: &mut [],
                table: &[],
            };
            crate::node::kernels::sid_oscillator(prepared, state, &mut io);
            out
        };
        let _ = run(
            &mut state,
            &[TimedControl::parameter(
                QuantumOffset::ZERO,
                SAMPLER_PITCH,
                ParameterValue::from_frequency(Hertz::A4),
            )],
        );
        run(
            &mut state,
            &[TimedControl::parameter(
                QuantumOffset::ZERO,
                SAMPLER_PITCH,
                ParameterValue::from_frequency(Hertz::ZERO),
            )],
        )
    };
    assert_eq!(
        run_seq(&prepared_snap),
        run_seq(&prepared_glide),
        "SID glide mode must match snap mode when pitch drops to 0 Hz"
    );
}

#[test]
fn control_reset_clears_glide_so_next_note_snaps() {
    let rate = SampleRate::new(RATE).unwrap();
    let settings = default_osc(Seconds::new(0.2).unwrap());
    let decay = (-1.0 / (0.2_f64 * f64::from(RATE))).exp();
    let prepared = PreparedNode::Oscillator(
        crate::voice::PreparedOscillator::new(
            settings,
            rate,
            PreparedPitchGlide::try_from_decay(decay).unwrap(),
        )
        .unwrap(),
    );
    let mut state = NodeState::initial(&prepared);

    let run_block = |state: &mut NodeState, controls: &[TimedControl]| {
        let mut out = [0.0_f32; QUANTUM_FRAMES as usize];
        let mut io = NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            sampler_maps: crate::sample::prepared::SamplerMapResources::default(),
            out: &mut out,
            channels: ChannelLayout::Mono,
            inputs: [InputBuffer::Unpatched; MAX_INPUTS],
            timeline: QuantumTimeline::linear(None),
            controls,
            slots: &[],
            samples: &[],
            scripts: crate::script::ScriptResources::default(),
            history: &mut [],
            table: &[],
        };
        crate::node::kernels::oscillator(&prepared, state, &mut io);
        out
    };

    let f_low = Hertz::new(220.0).unwrap();
    let f_high = Hertz::new(880.0).unwrap();
    // Play f_low, then reset + play f_high: must snap identically to a fresh state playing f_high.
    let _ = run_block(
        &mut state,
        &[
            TimedControl::parameter(
                QuantumOffset::ZERO,
                SAMPLER_PITCH,
                ParameterValue::from_frequency(f_low),
            ),
            TimedControl::parameter(QuantumOffset::ZERO, SAMPLER_TRIGGER, ParameterValue::ONE),
        ],
    );
    let after_reset = run_block(
        &mut state,
        &[
            TimedControl::parameter(
                QuantumOffset::ZERO,
                ControlIndex::RESET,
                ParameterValue::ZERO,
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                SAMPLER_PITCH,
                ParameterValue::from_frequency(f_high),
            ),
            TimedControl::parameter(QuantumOffset::ZERO, SAMPLER_TRIGGER, ParameterValue::ONE),
        ],
    );

    let mut fresh = NodeState::initial(&prepared);
    let fresh_out = run_block(
        &mut fresh,
        &[
            TimedControl::parameter(
                QuantumOffset::ZERO,
                SAMPLER_PITCH,
                ParameterValue::from_frequency(f_high),
            ),
            TimedControl::parameter(QuantumOffset::ZERO, SAMPLER_TRIGGER, ParameterValue::ONE),
        ],
    );
    assert_eq!(
        after_reset, fresh_out,
        "ControlIndex::RESET must clear glide state so the next note snaps"
    );
}
