//! End-to-end Core V2 falsifiers for per-note legato, glide, and vibrato.

use perty_engine::{
    articulation::{
        GlideInterpolation, GlideSource, NoteArticulation, NoteGlideIntent, NoteVibratoIntent,
        VibratoShape,
    },
    compile::{RenderConfig, compile},
    controller::{BipolarValue, NoteExpression},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain, StealingPolicy, VoiceAllocation,
    },
    plan::CompiledPlan,
    profile::HostProfile,
    publish::PublicationArbiter,
    quantities::{
        ChannelLayout, EventCount, Gain, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
        PitchCents, SampleRate, Seconds, Semitones, Velocity,
    },
    render::AudioBlockMut,
    schedule::{
        CompiledEventScheduler,
        exact::{
            ExactCompiledPayload,
            notes::{
                ExactNoteBuildLimits, ExactNoteEventCount, ExactNoteTarget, ProjectedNoteIntent,
                admit_projected_notes,
            },
        },
    },
    stream::StreamControl,
    tempo::{
        Bpm, MusicalTick, TempoMap,
        projection::{
            IntervalProjectionInput, ProjectionInputCount, ProjectionInterval, ProjectionLimits,
            ProjectionWork, project_intervals,
        },
    },
    time::{FrameCount, PlanPosition, SampleTime, StreamAnchor},
    tuning::PreparedTuning,
    voice::{
        EnvelopeShaping, FilterMode, FilterModel, MultimodeFilterSettings, OscillatorAntiAlias,
        OscillatorFmMode, OscillatorSettings, OscillatorUnisonCount, OscillatorWaveform,
        VoiceNoiseSeed,
    },
};

const RATE: f32 = 48_000.0;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

#[derive(Debug, Clone)]
struct TestIntent {
    id: u32,
    target: ExactNoteTarget,
}

impl ProjectedNoteIntent for TestIntent {
    const ADMITS_MONOPHONIC: bool = true;
    type LogicalKey = u32;
    fn logical_key(&self) -> &u32 {
        &self.id
    }
    fn target(&self) -> Option<ExactNoteTarget> {
        Some(self.target)
    }
}

fn harness_profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(RATE).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Mono,
    )
    .unwrap()
}

fn default_osc(waveform: OscillatorWaveform) -> OscillatorSettings {
    OscillatorSettings {
        waveform,
        frequency: Hertz::A4,
        detune: PitchCents::ZERO,
        octave: Semitones::ZERO,
        pulse_width: NormalizedValue::new(0.5).unwrap(),
        level: Gain::UNITY,
        phase: NormalizedValue::ZERO,
        fm_mode: OscillatorFmMode::Exponential,
        fm_amount: BipolarValue::ZERO,
        unison_voices: OscillatorUnisonCount::ONE,
        unison_detune: PitchCents::ZERO,
        unison_spread: NormalizedValue::ZERO,
        unison_phase_random: NormalizedValue::ZERO,
        cross_mod_amount: NormalizedValue::ZERO,
        anti_alias: OscillatorAntiAlias::PolyBlep,
        glide_time: Seconds::ZERO,
        seed: VoiceNoiseSeed::from_identity(1),
    }
}

fn default_filter() -> MultimodeFilterSettings {
    MultimodeFilterSettings {
        model: FilterModel::Standard,
        mode: FilterMode::Lowpass,
        cutoff: Hertz::new(300.0).unwrap(),
        resonance: NormalizedValue::new(0.1).unwrap(),
        drive: Gain::UNITY,
        key_tracking: NormalizedValue::FULL,
        envelope_amount: BipolarValue::ZERO,
        cutoff_mod: BipolarValue::ZERO,
        velocity_sensitivity: NormalizedValue::ZERO,
        morph: NormalizedValue::ZERO,
    }
}

fn build_osc_env_plan(
    voices: u32,
    allocation: VoiceAllocation,
    stealing: StealingPolicy,
    scope_glide: Seconds,
    attack_secs: f32,
    with_filter: bool,
) -> CompiledPlan {
    let osc = NodeId::new(1);
    let env = NodeId::new(2);
    let amp = NodeId::new(3);
    let filter = NodeId::new(4);
    let out = NodeId::new(5);

    let waveform = if with_filter {
        OscillatorWaveform::Sawtooth
    } else {
        OscillatorWaveform::Sine
    };
    let mut builder = GraphIr::builder()
        .node(
            osc,
            IrNodeKind::Oscillator {
                settings: default_osc(waveform),
            },
            ExecutionScope::Voice,
        )
        .node(
            env,
            IrNodeKind::Envelope {
                attack: Seconds::new(attack_secs).unwrap(),
                decay: Seconds::new(0.01).unwrap(),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.05).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .instrument_performance(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
            scope_glide,
            perty_engine::oversampling::InstrumentRate::Base,
            allocation,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(voices),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(voices),
            stealing,
            ..PlanDeclarations::default()
        });

    if with_filter {
        builder = builder
            .node(
                filter,
                IrNodeKind::MultimodeFilter {
                    settings: default_filter(),
                },
                ExecutionScope::Voice,
            )
            .connect(
                (osc, PortId::FIRST),
                (filter, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (filter, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            );
    } else {
        builder = builder.connect(
            (osc, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        );
    }

    let ir = builder
        .connect(
            (env, PortId::FIRST),
            (amp, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("valid voice graph");

    compile(&ir, &RenderConfig::new(harness_profile()))
        .into_plan()
        .expect("admitted plan")
}

fn build_notes(
    plan: &CompiledPlan,
    bpm: f64,
    specs: &[(u32, u64, u64, u8, NoteArticulation)],
) -> perty_engine::schedule::exact::notes::AdmittedProjectedNotes<TestIntent> {
    let slot = plan.resolve_note(NodeId::new(2)).unwrap();
    let map = TempoMap::new(Bpm::new(bpm).unwrap(), &[], SampleRate::new(RATE).unwrap()).unwrap();
    let inputs: Vec<_> = specs
        .iter()
        .map(
            |&(id, start, end, key, art)| IntervalProjectionInput::Interval {
                interval: ProjectionInterval::new(MusicalTick::new(start), MusicalTick::new(end))
                    .unwrap(),
                payload: TestIntent {
                    id,
                    target: ExactNoteTarget::new(slot, MidiNote::new(key).unwrap(), Velocity::FULL)
                        .with_articulation(art),
                },
            },
        )
        .collect();
    let projection = project_intervals(
        map,
        inputs,
        ProjectionLimits {
            inputs: ProjectionInputCount::new(256),
            work: ProjectionWork::new(100_000),
        },
    )
    .unwrap();
    admit_projected_notes(
        plan,
        projection,
        ExactNoteBuildLimits {
            events: ExactNoteEventCount::new(1024),
            work: ProjectionWork::new(100_000),
        },
    )
    .expect("projected notes admit")
}

fn render_stream(
    plan: &CompiledPlan,
    stream: &perty_engine::schedule::exact::AdmittedExactCompiledStream,
    total_frames: usize,
    block_size: usize,
) -> Vec<f32> {
    let (mut control, mut renderer) = StreamControl::open(plan.clone(), ORIGIN).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare_exact(&mut control, stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&harness_profile()).unwrap();
    let mut out = Vec::with_capacity(total_frames);
    let mut rendered = 0;
    while rendered < total_frames {
        let n = (total_frames - rendered).min(block_size);
        let mut block = vec![0.0_f32; n];
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                AudioBlockMut::new(&mut block, n, ChannelLayout::Mono).unwrap(),
            )
            .unwrap();
        out.extend_from_slice(&block);
        rendered += n;
    }
    out
}

fn estimate_zero_crossing_hz(samples: &[f32]) -> f32 {
    let mut crossings = 0usize;
    let mut first = None;
    let mut last = None;
    for i in 1..samples.len() {
        if samples[i - 1] <= 0.0 && samples[i] > 0.0 {
            if first.is_none() {
                first = Some(i);
            }
            last = Some(i);
            crossings += 1;
        }
    }
    let (Some(f), Some(l)) = (first, last) else {
        return 0.0;
    };
    if crossings < 2 || l <= f {
        return 0.0;
    }
    ((crossings - 1) as f32) * RATE / ((l - f) as f32)
}

fn rms(samples: &[f32]) -> f32 {
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len().max(1) as f64).sqrt() as f32
}

#[test]
fn abutting_legato_continues_envelope_without_retrigger_and_gap_starts_fresh() {
    let plan = build_osc_env_plan(
        4,
        VoiceAllocation::Polyphonic,
        StealingPolicy::None,
        Seconds::ZERO,
        0.15,
        false,
    );

    // 1. Abutting C4 [0, 960) -> E4 [960, 1920) with incoming legato=true.
    let legato_art = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };
    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 960, 60, NoteArticulation::NONE),
            (2, 960, 1920, 64, legato_art),
        ],
    );
    let events = admitted.stream().events();
    assert_eq!(
        events.len(),
        3,
        "expected NoteOn -> Legato Repitch -> NoteOff"
    );
    assert!(matches!(
        events[0].payload(),
        ExactCompiledPayload::NoteOn { .. }
    ));
    assert!(matches!(
        events[1].payload(),
        ExactCompiledPayload::Expression {
            expression: NoteExpression::Legato { key, .. },
            ..
        } if key.as_u8() == 64
    ));
    assert!(matches!(
        events[2].payload(),
        ExactCompiledPayload::NoteOff { .. }
    ));

    // Render across the boundary (tick 960 @ 120 BPM = 0.5 s = frame 24_000).
    let pcm = render_stream(&plan, admitted.stream(), 40_000, 64);
    let pre_rms = rms(&pcm[20_000..23_500]);
    let post_rms = rms(&pcm[24_100..25_500]);
    assert!(
        post_rms > pre_rms * 0.85,
        "abutting legato must not restart slow attack envelope: pre={pre_rms}, post={post_rms}"
    );
    let post_hz = estimate_zero_crossing_hz(&pcm[25_000..35_000]);
    assert!(
        (post_hz - 329.63).abs() < 4.0,
        "pitch must move to E4 (~329.6 Hz), got {post_hz}"
    );

    // 2. 1-tick gap must NOT infer a legato tie.
    let gap_admitted = build_notes(
        &plan,
        960.0,
        &[
            (1, 0, 479, 60, NoteArticulation::NONE),
            (2, 480, 960, 64, legato_art),
        ],
    );
    assert_eq!(
        gap_admitted.stream().events().len(),
        4,
        "a musical gap must emit NoteOn, NoteOff, NoteOn, NoteOff (never infer a tie)"
    );
    assert!(
        gap_admitted
            .stream()
            .events()
            .iter()
            .all(|e| !matches!(e.payload(), ExactCompiledPayload::Expression { .. })),
        "a musical gap must never emit Legato repitch"
    );
}

#[test]
fn overlapping_polyphonic_legato_retires_predecessor_release_and_chord_matches_deterministically() {
    let plan = build_osc_env_plan(
        8,
        VoiceAllocation::Polyphonic,
        StealingPolicy::None,
        Seconds::ZERO,
        0.005,
        false,
    );
    let legato = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };

    // Overlapping C4 [0, 960) -> E4 [480, 1440) (legato): release of C4 at 960 must NOT cut E4.
    let overlap = build_notes(
        &plan,
        120.0,
        &[
            (10, 0, 960, 60, NoteArticulation::NONE),
            (20, 480, 1440, 64, legato),
        ],
    );
    let events = overlap.stream().events();
    assert_eq!(events.len(), 3);
    assert_eq!(events[2].position().as_u64(), 36_000);

    // The same notes on two tracks of one instrument are two on/off pairs.
    let other = NoteArticulation {
        lane: perty_engine::articulation::NoteLane::new(1),
        ..legato
    };
    let apart = build_notes(
        &plan,
        120.0,
        &[
            (10, 0, 960, 60, NoteArticulation::NONE),
            (20, 480, 1440, 64, other),
        ],
    );
    assert_eq!(apart.stream().events().len(), 4);

    // Two simultaneous legato successors over a 3-note chord (C4=60, E4=64, G4=67):
    // D4=62 (legato) and F#4=66 (legato). Must match 1-to-1 regardless of input order!
    let forward = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 960, 60, NoteArticulation::NONE),
            (2, 0, 960, 64, NoteArticulation::NONE),
            (3, 0, 960, 67, NoteArticulation::NONE),
            (4, 480, 1440, 62, legato),
            (5, 480, 1440, 66, legato),
        ],
    );
    let reversed = build_notes(
        &plan,
        120.0,
        &[
            (5, 480, 1440, 66, legato),
            (4, 480, 1440, 62, legato),
            (3, 0, 960, 67, NoteArticulation::NONE),
            (2, 0, 960, 64, NoteArticulation::NONE),
            (1, 0, 960, 60, NoteArticulation::NONE),
        ],
    );
    let legato_pairs =
        |admitted: &perty_engine::schedule::exact::notes::AdmittedProjectedNotes<TestIntent>| {
            admitted
                .stream()
                .events()
                .iter()
                .filter_map(|e| match e.payload() {
                    ExactCompiledPayload::Expression {
                        key,
                        expression: NoteExpression::Legato { key: next, .. },
                        ..
                    } => Some((e.position().as_u64(), key.as_u8(), next.as_u8())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
    let p_fwd = legato_pairs(&forward);
    let p_rev = legato_pairs(&reversed);
    assert_eq!(
        p_fwd, p_rev,
        "chord legato matching must be invariant to input order"
    );
    assert_eq!(p_fwd.len(), 2);
    assert_eq!(p_fwd[0], (12_000, 60, 62));
    assert_eq!(p_fwd[1], (12_000, 67, 66));
}

#[test]
fn mono_legato_suppresses_retrigger_and_falls_back_on_release() {
    let plan = build_osc_env_plan(
        2,
        VoiceAllocation::Mono,
        StealingPolicy::None,
        Seconds::ZERO,
        0.005,
        false,
    );
    let legato = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };
    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 960, 60, NoteArticulation::NONE),
            (2, 240, 480, 67, legato),
        ],
    );
    let events = admitted.stream().events();
    assert!(
        matches!(events[0].payload(), ExactCompiledPayload::NoteOn { key, .. } if key.as_u8() == 60)
    );
    assert!(matches!(
        events[1].payload(),
        ExactCompiledPayload::Expression {
            expression: NoteExpression::Legato { key, .. },
            ..
        } if key.as_u8() == 67
    ));
    assert!(matches!(
        events[2].payload(),
        ExactCompiledPayload::NoteOff { .. }
    ));
    assert!(
        matches!(events[3].payload(), ExactCompiledPayload::NoteOn { key, .. } if key.as_u8() == 60)
    );
    assert!(matches!(
        events[4].payload(),
        ExactCompiledPayload::NoteOff { .. }
    ));
}

#[test]
fn stolen_polyphonic_predecessor_falls_back_to_ordinary_attack() {
    let plan = build_osc_env_plan(
        2,
        VoiceAllocation::Polyphonic,
        StealingPolicy::Oldest {
            fade: FrameCount::new(64),
        },
        Seconds::ZERO,
        0.005,
        false,
    );
    let legato = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };
    // A [0, 1440) stolen by C at 240; B & C release at 360 -> at 480 ONLY stolen A is still open.
    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 1440, 60, NoteArticulation::NONE),
            (2, 120, 360, 64, NoteArticulation::NONE),
            (3, 240, 360, 67, NoteArticulation::NONE),
            (4, 480, 960, 61, legato),
        ],
    );
    let d_event = admitted
        .stream()
        .events()
        .iter()
        .find(|e| e.position().as_u64() == 12_000)
        .expect("D event at tick 480 (frame 12_000)");
    assert!(
        matches!(d_event.payload(), ExactCompiledPayload::NoteOn { key, .. } if key.as_u8() == 61),
        "stolen predecessor must fall back to ordinary attack, got {:?}",
        d_event.payload()
    );
    let pcm = render_stream(&plan, admitted.stream(), 24_000, 64);
    assert!(rms(&pcm[13_000..22_000]) > 0.1, "D must sound audibly");
}

#[test]
fn explicit_zero_glide_overrides_scope_glide_and_vibrato_is_not_damped_by_scope_glide() {
    let plan = build_osc_env_plan(
        2,
        VoiceAllocation::Legato,
        StealingPolicy::None,
        Seconds::new(1.0).unwrap(),
        0.002,
        false,
    );

    let snap_art = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: Some(
            NoteGlideIntent::new(
                GlideSource::Relative(Semitones::new(0.0).unwrap()),
                Seconds::ZERO,
                GlideInterpolation::Continuous,
            )
            .unwrap(),
        ),
        vibrato: None,
    };
    let snap_notes = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 480, 60, NoteArticulation::NONE),
            (2, 480, 1440, 72, snap_art),
        ],
    );
    let pcm_snap = render_stream(&plan, snap_notes.stream(), 24_000, 64);
    let snap_hz = estimate_zero_crossing_hz(&pcm_snap[12_200..14_200]);
    assert!(
        (snap_hz - 523.25).abs() < 8.0,
        "explicit 0ms glide must override 1.0s scope glide, got {snap_hz} Hz"
    );

    let vib_art = NoteArticulation {
        lane: Default::default(),
        legato: false,
        glide: None,
        vibrato: Some(
            NoteVibratoIntent::new(
                Semitones::new(12.0).unwrap(),
                Hertz::new(10.0).unwrap(),
                Seconds::ZERO,
                VibratoShape::Square,
            )
            .unwrap(),
        ),
    };
    let vib_notes = build_notes(&plan, 120.0, &[(1, 0, 960, 60, vib_art)]);
    let pcm_vib = render_stream(&plan, vib_notes.stream(), 9_600, 64);
    let hi_hz = estimate_zero_crossing_hz(&pcm_vib[200..2_200]);
    let lo_hz = estimate_zero_crossing_hz(&pcm_vib[2_600..4_600]);
    assert!(
        (hi_hz - 523.25).abs() < 12.0 && (lo_hz - 130.81).abs() < 12.0,
        "vibrato must apply post-glide without attenuation: hi={hi_hz}, lo={lo_hz}"
    );
}

#[test]
fn plain_successor_clears_previous_articulation_and_blocks_are_partition_invariant() {
    let plan = build_osc_env_plan(
        2,
        VoiceAllocation::Legato,
        StealingPolicy::None,
        Seconds::ZERO,
        0.002,
        true,
    );
    let articulated = NoteArticulation {
        lane: Default::default(),
        legato: false,
        glide: Some(
            NoteGlideIntent::new(
                GlideSource::Relative(Semitones::new(12.0).unwrap()),
                Seconds::new(0.1).unwrap(),
                GlideInterpolation::Continuous,
            )
            .unwrap(),
        ),
        vibrato: Some(
            NoteVibratoIntent::new(
                Semitones::new(2.0).unwrap(),
                Hertz::new(8.0).unwrap(),
                Seconds::new(0.02).unwrap(),
                VibratoShape::Sine,
            )
            .unwrap(),
        ),
    };
    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 360, 60, articulated),
            (2, 480, 960, 60, NoteArticulation::NONE),
        ],
    );

    let reference = render_stream(&plan, admitted.stream(), 24_000, 64);
    for block in [37, 127, 256] {
        let other = render_stream(&plan, admitted.stream(), 24_000, block);
        assert_eq!(reference.len(), other.len());
        for (i, (&a, &b)) in reference.iter().zip(&other).enumerate() {
            assert_eq!(
                a.to_bits(),
                b.to_bits(),
                "partition invariance violated at sample {i} for block={block}"
            );
        }
    }

    let q1_hz = estimate_zero_crossing_hz(&reference[13_000..15_500]);
    let q2_hz = estimate_zero_crossing_hz(&reference[16_000..18_500]);
    assert!(
        (q1_hz - 261.63).abs() < 4.0 && (q2_hz - 261.63).abs() < 4.0,
        "plain successor must clear prior vibrato/glide: q1={q1_hz}, q2={q2_hz}"
    );
}

#[test]
fn filter_key_tracking_follows_explicit_glide_but_ignores_vibrato() {
    // Constant broadband signal (global Sawtooth at 1500 Hz) routed through voice MultimodeFilter
    // with cutoff=300 Hz, key_tracking=1.0:
    // - Explicit +24 st glide raises filter cutoff by 4x (1200 Hz) at onset -> much higher RMS!
    // - Vibrato (+/- 24 st) must NOT move filter cutoff -> identical RMS to plain note!
    let src = NodeId::new(10);
    let env = NodeId::new(2);
    let flt = NodeId::new(12);
    let amp = NodeId::new(13);
    let out = NodeId::new(14);
    let ir = GraphIr::builder()
        .node(
            src,
            IrNodeKind::Saw {
                frequency: Hertz::new(1_500.0).unwrap(),
                amplitude: perty_engine::quantities::Amplitude::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            env,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(
            flt,
            IrNodeKind::MultimodeFilter {
                settings: default_filter(),
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (src, PortId::FIRST),
            (flt, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (flt, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (env, PortId::FIRST),
            (amp, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(1),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let plan = compile(&ir, &RenderConfig::new(harness_profile()))
        .into_plan()
        .unwrap();

    let plain = build_notes(&plan, 120.0, &[(1, 0, 480, 60, NoteArticulation::NONE)]);
    let glided = build_notes(
        &plan,
        120.0,
        &[(
            1,
            0,
            480,
            60,
            NoteArticulation {
                lane: Default::default(),
                legato: false,
                glide: Some(
                    NoteGlideIntent::new(
                        GlideSource::Relative(Semitones::new(24.0).unwrap()),
                        Seconds::new(0.2).unwrap(),
                        GlideInterpolation::Continuous,
                    )
                    .unwrap(),
                ),
                vibrato: None,
            },
        )],
    );
    let vibrato_only = build_notes(
        &plan,
        120.0,
        &[(
            1,
            0,
            480,
            60,
            NoteArticulation {
                lane: Default::default(),
                legato: false,
                glide: None,
                vibrato: Some(
                    NoteVibratoIntent::new(
                        Semitones::new(24.0).unwrap(),
                        Hertz::new(10.0).unwrap(),
                        Seconds::ZERO,
                        VibratoShape::Square,
                    )
                    .unwrap(),
                ),
            },
        )],
    );

    let pcm_plain = render_stream(&plan, plain.stream(), 4_800, 64);
    let pcm_glide = render_stream(&plan, glided.stream(), 4_800, 64);
    let pcm_vib = render_stream(&plan, vibrato_only.stream(), 4_800, 64);

    assert!(
        rms(&pcm_glide[128..1_024]) > rms(&pcm_plain[128..1_024]) * 1.5,
        "explicit glide must move filter key tracking"
    );
    for (i, (&a, &b)) in pcm_plain.iter().zip(&pcm_vib).enumerate() {
        assert_eq!(
            a.to_bits(),
            b.to_bits(),
            "vibrato must not modulate filter key tracking (diff at frame {i})"
        );
    }
}

#[test]
fn mid_quantum_plain_note_clears_prior_articulation_across_subsequent_quanta() {
    // Regression for Codex P1: switching from an articulated note to a plain note partway
    // through a quantum must not leave `lane.active_in_quantum` set and replay stale pitch
    // modulation on subsequent quanta.
    let plan = build_osc_env_plan(
        1,
        VoiceAllocation::Mono,
        StealingPolicy::None,
        Seconds::ZERO,
        0.001,
        false,
    );

    // At 120 BPM & 48 kHz, 1 tick = 25 frames; tick 14 = 350 frames (quantum 5, offset 30 -> mid-quantum!).
    let vib = NoteArticulation {
        lane: Default::default(),
        legato: false,
        glide: None,
        vibrato: Some(
            NoteVibratoIntent::new(
                Semitones::new(12.0).unwrap(),
                Hertz::new(20.0).unwrap(),
                Seconds::ZERO,
                VibratoShape::Square,
            )
            .unwrap(),
        ),
    };
    let articulated_then_plain = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 14, 60, vib),
            (2, 14, 960, 69, NoteArticulation::NONE),
        ],
    );
    let pcm = render_stream(&plan, articulated_then_plain.stream(), 12_000, 64);

    // Check multiple later windows across many quanta: must remain flat A4 (440 Hz),
    // never oscillating +/- 12 st (220 Hz / 880 Hz).
    for start in [1_024, 3_072, 6_144, 8_192] {
        let hz = estimate_zero_crossing_hz(&pcm[start..start + 2_048]);
        assert!(
            (hz - 440.0).abs() < 3.0,
            "stale articulation replayed at frame {start}: expected 440 Hz, got {hz:.2} Hz"
        );
    }
}

#[test]
fn mono_legato_successor_resumes_with_fresh_reference_after_interruption() {
    // Regression for Codex P1: on Mono, A starts, B joins A via per-note legato, C interrupts B
    // with an ordinary attack and releases while B is still held. Resuming B must mint a fresh
    // ExactNoteReference rather than reusing A's occurrence (which would fail DuplicateNoteOn).
    let plan = build_osc_env_plan(
        2,
        VoiceAllocation::Mono,
        StealingPolicy::None,
        Seconds::ZERO,
        0.001,
        false,
    );
    let legato = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };

    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 1920, 60, NoteArticulation::NONE),   // A (C4)
            (2, 480, 1920, 64, legato),                 // B (E4) joins A with legato
            (3, 960, 1440, 67, NoteArticulation::NONE), // C (G4) interrupts B
        ],
    );
    let pcm = render_stream(&plan, admitted.stream(), 48_000, 64);

    // After C releases at tick 1440 (frame 36_000), B (E4 ~329.63 Hz) must resume cleanly.
    let resumed_hz = estimate_zero_crossing_hz(&pcm[37_000..45_000]);
    assert!(
        (resumed_hz - 329.63).abs() < 4.0,
        "expected resumed B at E4 (~329.63 Hz), got {resumed_hz:.2} Hz"
    );
}

#[test]
fn polyphonic_legato_never_matches_across_distinct_note_targets() {
    // Regression for Codex P1: two distinct polyphonic note targets (both without
    // scope_instrument) must never pair a legato note on target B with a live note on target A.
    let env_a = NodeId::new(1);
    let osc_a = NodeId::new(2);
    let amp_a = NodeId::new(3);
    let env_b = NodeId::new(4);
    let osc_b = NodeId::new(5);
    let amp_b = NodeId::new(6);
    let mix = NodeId::new(7);
    let out = NodeId::new(8);

    let ir = GraphIr::builder()
        .node(
            osc_a,
            IrNodeKind::Oscillator {
                settings: default_osc(OscillatorWaveform::Sine),
            },
            ExecutionScope::Voice,
        )
        .node(
            env_a,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.002).unwrap(),
                decay: Seconds::new(0.002).unwrap(),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.005).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp_a, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(
            osc_b,
            IrNodeKind::Oscillator {
                settings: default_osc(OscillatorWaveform::Sine),
            },
            ExecutionScope::Voice,
        )
        .node(
            env_b,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.002).unwrap(),
                decay: Seconds::new(0.002).unwrap(),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.005).unwrap(),
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp_b, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(mix, IrNodeKind::Mix, ExecutionScope::Global)
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .instrument_performance(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
            Seconds::ZERO,
            perty_engine::oversampling::InstrumentRate::Base,
            VoiceAllocation::Polyphonic,
        )
        .connect(
            (osc_a, PortId::FIRST),
            (amp_a, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (env_a, PortId::FIRST),
            (amp_a, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (osc_b, PortId::FIRST),
            (amp_b, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (env_b, PortId::FIRST),
            (amp_b, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (amp_a, PortId::FIRST),
            (mix, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (amp_b, PortId::FIRST),
            (mix, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (mix, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(4),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let stereo_profile = HostProfile::harness(
        SampleRate::new(RATE).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let plan = compile(&ir, &RenderConfig::new(stereo_profile))
        .into_plan()
        .unwrap();
    let slot_a = plan.resolve_note(env_a).unwrap();
    let slot_b = plan.resolve_note(env_b).unwrap();
    assert_ne!(slot_a, slot_b);

    let tempo = TempoMap::new(Bpm::new(120.0).unwrap(), &[], plan.sample_rate()).unwrap();
    let legato = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };
    let inputs = vec![
        IntervalProjectionInput::Interval {
            interval: ProjectionInterval::new(MusicalTick::new(0), MusicalTick::new(960)).unwrap(),
            payload: TestIntent {
                id: 1,
                target: ExactNoteTarget::new(slot_a, MidiNote::new(60).unwrap(), Velocity::FULL),
            },
        },
        IntervalProjectionInput::Interval {
            interval: ProjectionInterval::new(MusicalTick::new(480), MusicalTick::new(1440))
                .unwrap(),
            payload: TestIntent {
                id: 2,
                target: ExactNoteTarget::new(slot_b, MidiNote::new(64).unwrap(), Velocity::FULL)
                    .with_articulation(legato),
            },
        },
    ];
    let projection = project_intervals(
        tempo,
        inputs,
        ProjectionLimits {
            inputs: ProjectionInputCount::new(16),
            work: ProjectionWork::new(10_000),
        },
    )
    .unwrap();
    let admitted = admit_projected_notes(
        &plan,
        projection,
        ExactNoteBuildLimits {
            events: ExactNoteEventCount::new(64),
            work: ProjectionWork::new(10_000),
        },
    )
    .unwrap();

    assert_eq!(
        admitted.stream().events().len(),
        4,
        "distinct polyphonic note targets must emit independent NoteOn/NoteOff pairs"
    );
    assert!(
        admitted
            .stream()
            .events()
            .iter()
            .all(|e| !matches!(e.payload(), ExactCompiledPayload::Expression { .. })),
        "legato on slot B must never repitch a predecessor on slot A"
    );
}

#[test]
fn ordinary_simultaneous_mono_notes_preserve_documented_input_tie_order() {
    // Regression for Codex P2: ordinary simultaneous notes without per-note legato must keep
    // their documented input tie order (descending pitch [E4, C4] leaves C4 sounding).
    let plan = build_osc_env_plan(
        2,
        VoiceAllocation::Mono,
        StealingPolicy::None,
        Seconds::ZERO,
        0.001,
        false,
    );
    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 960, 64, NoteArticulation::NONE), // E4 first
            (2, 0, 960, 60, NoteArticulation::NONE), // C4 second -> must win
        ],
    );
    let pcm = render_stream(&plan, admitted.stream(), 16_000, 64);
    let hz = estimate_zero_crossing_hz(&pcm[4_000..12_000]);
    assert!(
        (hz - 261.63).abs() < 3.0,
        "second input C4 (~261.63 Hz) must win on ordinary simultaneous Mono tie, got {hz:.2} Hz"
    );
}

#[test]
fn simultaneous_mono_legato_successors_never_repitch_closed_occurrence() {
    // Regression for Codex reread P1: on a Mono target, A (0-960) is superseded by B (480-960),
    // then C (960-1440, legato) and D (960-1440, legato) start simultaneously at 960. C claims B;
    // D must not skip past C onto A's already-ended occurrence.
    let plan = build_osc_env_plan(
        2,
        VoiceAllocation::Mono,
        StealingPolicy::None,
        Seconds::ZERO,
        0.001,
        false,
    );
    let legato = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };
    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 960, 60, NoteArticulation::NONE),   // A
            (2, 480, 960, 64, NoteArticulation::NONE), // B (closes A)
            (3, 960, 1440, 65, legato),                // C (claims B)
            (4, 960, 1440, 67, legato),                // D (must not repitch closed A)
        ],
    );
    let pcm = render_stream(&plan, admitted.stream(), 36_000, 64);
    // D (G4 ~392.0 Hz) supersedes C at tick 960 (frame 24_000).
    let hz = estimate_zero_crossing_hz(&pcm[26_000..34_000]);
    assert!(
        (hz - 392.0).abs() < 4.0,
        "expected G4 (~392.0 Hz) from D after simultaneous Mono legato, got {hz:.2} Hz"
    );
}

#[test]
fn unmatched_ordinary_releases_preserve_input_tie_order_with_legato_present() {
    // Regression for Codex reread P2: when a legato successor claims a closer overlapping
    // predecessor at tick 960, unrelated ordinary releases at tick 960 must stay in their exact
    // input tie order (and precede the legato repitch).
    let plan = build_osc_env_plan(
        8,
        VoiceAllocation::Polyphonic,
        StealingPolicy::None,
        Seconds::ZERO,
        0.001,
        false,
    );
    let legato = NoteArticulation {
        lane: Default::default(),
        legato: true,
        glide: None,
        vibrato: None,
    };
    // Input order for releases at tick 960: key 67 (id 1), key 60 (id 2), key 64 (id 3).
    // Meanwhile overlapping key 72 (id 4, 0..1440) is closer to legato key 74 (id 5, 960..1440).
    let admitted = build_notes(
        &plan,
        120.0,
        &[
            (1, 0, 960, 67, NoteArticulation::NONE),
            (2, 0, 960, 60, NoteArticulation::NONE),
            (3, 0, 960, 64, NoteArticulation::NONE),
            (4, 0, 1440, 72, NoteArticulation::NONE),
            (5, 960, 1440, 74, legato),
        ],
    );
    let at_960: Vec<_> = admitted
        .stream()
        .events()
        .iter()
        .filter(|e| e.position().as_u64() == 24_000)
        .map(|e| match e.payload() {
            ExactCompiledPayload::NoteOff { key, .. } => ("off", key.as_u8()),
            ExactCompiledPayload::Expression {
                expression: NoteExpression::Legato { key, .. },
                ..
            } => ("legato", key.as_u8()),
            _ => ("other", 0),
        })
        .collect();
    assert_eq!(
        at_960,
        vec![("off", 67), ("off", 60), ("off", 64), ("legato", 74)],
        "unmatched releases at tick 960 must retain exact input order ahead of legato repitch"
    );
}
