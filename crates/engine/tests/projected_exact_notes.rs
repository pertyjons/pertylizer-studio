use std::cell::Cell;

use perty_engine::{
    compile::{RenderConfig, compile},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain, StealingPolicy,
    },
    plan::CompiledPlan,
    profile::HostProfile,
    publish::PublicationArbiter,
    quantities::{
        Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
        SampleRate, Seconds, Velocity,
    },
    render::AudioBlockMut,
    schedule::{
        AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent,
        exact::{AdmittedExactCompiledStream, ExactCompiledPayload, notes::*},
    },
    stream::StreamControl,
    tempo::{Bpm, MusicalTick, TempoMap, projection::*},
    time::{FrameCount, PlanPosition, SampleTime, StreamAnchor},
    tuning::PreparedTuning,
};

const ENVELOPE: NodeId = NodeId::new(2);
fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap()
}
fn plan(voices: HeldNoteCount, stealing: StealingPolicy) -> CompiledPlan {
    let oscillator = NodeId::new(1);
    let amplifier = NodeId::new(3);
    let output = NodeId::new(4);
    // Linear, with no post-sum gain or voice-index seed: two voice terms can be
    // compared bit-for-bit with the sum of the same plan rendering each alone.
    let graph = GraphIr::builder()
        .node(
            oscillator,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).unwrap(),
                amplitude: Amplitude::new(0.25).unwrap(),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amplifier, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (oscillator, PortId::FIRST),
            (amplifier, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (amplifier, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (amplifier, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: voices,
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: voices,
            stealing,
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    compile(&graph, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap()
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Namespace(u128);
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SourceId(u64);
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct LogicalKey {
    namespace: Namespace,
    source: SourceId,
}
#[derive(Debug)]
struct Intent {
    logical: LogicalKey,
    target: Option<ExactNoteTarget>,
    target_reads: Cell<usize>,
}
impl ProjectedNoteIntent for Intent {
    type LogicalKey = LogicalKey;
    fn logical_key(&self) -> &Self::LogicalKey {
        &self.logical
    }
    fn target(&self) -> Option<ExactNoteTarget> {
        self.target_reads.set(self.target_reads.get() + 1);
        self.target
    }
}
fn intent(source: u64, target: Option<ExactNoteTarget>) -> Intent {
    Intent {
        logical: LogicalKey {
            namespace: Namespace(1),
            source: SourceId(source),
        },
        target,
        target_reads: Cell::new(0),
    }
}
fn target(plan: &CompiledPlan, velocity: Velocity) -> ExactNoteTarget {
    ExactNoteTarget::new(
        plan.resolve_note(ENVELOPE).unwrap(),
        MidiNote::new(60).unwrap(),
        velocity,
    )
}
fn note(
    plan: &CompiledPlan,
    source: u64,
    start: u64,
    end: u64,
    velocity: Velocity,
) -> IntervalProjectionInput<Intent> {
    IntervalProjectionInput::Interval {
        interval: ProjectionInterval::new(MusicalTick::new(start), MusicalTick::new(end)).unwrap(),
        payload: intent(source, Some(target(plan, velocity))),
    }
}
fn projection(
    inputs: Vec<IntervalProjectionInput<Intent>>,
    bpm: f64,
) -> PreparedIntervalProjection<Intent> {
    project_intervals(
        TempoMap::new(
            Bpm::new(bpm).unwrap(),
            &[],
            SampleRate::new(48000.0).unwrap(),
        )
        .unwrap(),
        inputs,
        ProjectionLimits {
            inputs: ProjectionInputCount::new(10000),
            work: ProjectionWork::new(100000),
        },
    )
    .unwrap()
}
fn limits() -> ExactNoteBuildLimits {
    ExactNoteBuildLimits {
        events: ExactNoteEventCount::new(20000),
        work: ProjectionWork::new(1000000),
    }
}
fn build(
    plan: &CompiledPlan,
    inputs: Vec<IntervalProjectionInput<Intent>>,
    bpm: f64,
) -> AdmittedProjectedNotes<Intent> {
    admit_projected_notes(plan, projection(inputs, bpm), limits()).unwrap()
}

fn render(
    plan: &CompiledPlan,
    stream: &AdmittedExactCompiledStream,
    blocks: &[usize],
) -> (Vec<f32>, usize) {
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut scheduler = CompiledEventScheduler::prepare_exact(&mut control, stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();
    let mut out = Vec::new();
    let mut sizes = blocks.iter().copied().cycle();
    while out.len() < 512 {
        let frames = sizes.next().unwrap().min(512 - out.len());
        let mut samples = vec![0.0; frames];
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono).unwrap(),
            )
            .unwrap();
        out.extend(samples);
    }
    assert!(scheduler.is_complete());
    (out, scheduler.released_after_steal())
}

#[test]
fn crossing_equal_keys_release_their_own_voices_and_render_independently_of_callback_partition() {
    let plan = plan(HeldNoteCount::measured(2), StealingPolicy::None);
    let soft = Velocity::new(0.25).unwrap();
    let loud = Velocity::new(0.75).unwrap();
    let both = build(
        &plan,
        vec![note(&plan, 1, 0, 128, soft), note(&plan, 2, 32, 192, loud)],
        3000.0,
    );
    let a = both.references()[0].unwrap();
    let b = both.references()[1].unwrap();
    assert_ne!(a, b);
    assert_eq!(
        both.stream()
            .events()
            .iter()
            .map(|e| e.position().as_u64())
            .collect::<Vec<_>>(),
        [0, 32, 128, 192]
    );
    assert!(
        matches!(both.stream().events()[2].payload(), ExactCompiledPayload::NoteOff { note, .. } if note == a)
    );
    assert!(
        matches!(both.stream().events()[3].payload(), ExactCompiledPayload::NoteOff { note, .. } if note == b)
    );
    let (whole, steals) = render(&plan, both.stream(), &[256]);
    assert_eq!(steals, 0);
    let with_omission = build(
        &plan,
        vec![
            IntervalProjectionInput::Omitted(intent(99, None)),
            note(&plan, 1, 0, 128, soft),
            note(&plan, 2, 32, 192, loud),
        ],
        3000.0,
    );
    assert_eq!(render(&plan, with_omission.stream(), &[256]).0, whole);
    assert_eq!(
        render(&plan, both.stream(), &[1, 37, 128, 256, 64, 3]).0,
        whole
    );
    let alone_a = build(&plan, vec![note(&plan, 1, 0, 128, soft)], 3000.0);
    let alone_b = build(&plan, vec![note(&plan, 2, 32, 192, loud)], 3000.0);
    let a = render(&plan, alone_a.stream(), &[256]).0;
    let b = render(&plan, alone_b.stream(), &[256]).0;
    for ((actual, a), b) in whole.iter().zip(a).zip(b) {
        assert_eq!(*actual, a + b);
    }
    assert!(whole[192..256].iter().any(|v| *v != 0.0));
    assert!(whole[256..].iter().all(|v| *v == 0.0));
    // The same keyed source program releases the newest equal key at frame 128.
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let key = MidiNote::new(60).unwrap();
    let keyed = AdmittedCompiledStream::admit(
        &plan,
        &[
            PlanEvent::new(
                PlanPosition::new(0),
                CompiledPayload::NoteOn {
                    slot,
                    key,
                    velocity: soft,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(32),
                CompiledPayload::NoteOn {
                    slot,
                    key,
                    velocity: loud,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(128),
                CompiledPayload::NoteOff { slot, key },
            ),
            PlanEvent::new(
                PlanPosition::new(192),
                CompiledPayload::NoteOff { slot, key },
            ),
        ],
    )
    .unwrap();
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &keyed).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&profile()).unwrap();
    let mut wrong = vec![0.0; 512];
    for chunk in wrong.chunks_mut(256) {
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                AudioBlockMut::new(chunk, 256, ChannelLayout::Mono).unwrap(),
            )
            .unwrap();
    }
    assert_ne!(whole, wrong);
}

#[test]
fn a_full_capacity_release_retrigger_tie_does_not_steal() {
    let plan = plan(
        HeldNoteCount::measured(1),
        StealingPolicy::Oldest {
            fade: FrameCount::new(128),
        },
    );
    let result = build(
        &plan,
        vec![
            note(&plan, 1, 0, 64, Velocity::FULL),
            note(&plan, 2, 64, 256, Velocity::FULL),
        ],
        3000.0,
    );
    let events = result.stream().events();
    assert_eq!(events[1].position(), events[2].position());
    assert!(matches!(
        events[1].payload(),
        ExactCompiledPayload::NoteOff { .. }
    ));
    assert!(matches!(
        events[2].payload(),
        ExactCompiledPayload::NoteOn { .. }
    ));
    assert_eq!(render(&plan, result.stream(), &[256]).1, 0);
}

#[test]
fn quantized_subframe_overlap_releases_before_an_earlier_tick_start_without_stealing() {
    let plan = plan(
        HeldNoteCount::measured(1),
        StealingPolicy::Oldest {
            fade: FrameCount::new(128),
        },
    );
    let result = build(
        &plan,
        vec![
            note(&plan, 1, 0, 14, Velocity::FULL),
            note(&plan, 2, 11, 200, Velocity::FULL),
        ],
        30000.0,
    );
    // The start at tick 11 precedes the release at tick 14 musically. Both
    // quantize to frame 1; the native policy removes that sub-frame overlap.
    let events = result.stream().events();
    assert_eq!(events[1].position().as_u64(), 1);
    assert_eq!(events[2].position().as_u64(), 1);
    let (_, releases_after_steal) = render(&plan, result.stream(), &[256]);
    assert_eq!(
        releases_after_steal, 0,
        "quantized overlap must not force a steal"
    );
    assert!(matches!(
        events[1].payload(),
        ExactCompiledPayload::NoteOff { .. }
    ));
    assert!(matches!(
        events[2].payload(),
        ExactCompiledPayload::NoteOn { .. }
    ));
    assert_eq!(result.event_inputs()[1].note_input().unwrap().get(), 0);
    assert_eq!(result.event_inputs()[2].note_input().unwrap().get(), 1);
}

#[test]
fn musical_ticks_order_quantized_starts_but_exact_tick_ties_use_declared_input_order() {
    let plan = plan(HeldNoteCount::measured(2), StealingPolicy::None);
    let result = build(
        &plan,
        vec![
            note(&plan, 2, 2, 200, Velocity::FULL),
            note(&plan, 1, 1, 100, Velocity::new(0.25).unwrap()),
        ],
        30000.0,
    );
    assert_eq!(
        result.stream().events()[0].position(),
        result.stream().events()[1].position()
    );
    assert_eq!(result.event_inputs()[0].note_input().unwrap().get(), 1);
    assert_eq!(result.event_inputs()[1].note_input().unwrap().get(), 0);
    let tied = build(
        &plan,
        vec![
            note(&plan, 2, 1, 200, Velocity::FULL),
            note(&plan, 1, 1, 100, Velocity::new(0.25).unwrap()),
        ],
        30000.0,
    );
    assert_eq!(tied.event_inputs()[0].note_input().unwrap().get(), 0);
    assert_eq!(tied.event_inputs()[1].note_input().unwrap().get(), 1);
}

#[test]
fn omitted_and_collapsed_inputs_have_no_reference_and_empty_batches_admit() {
    let plan = plan(HeldNoteCount::measured(2), StealingPolicy::None);
    let result = build(
        &plan,
        vec![
            note(&plan, 1, 0, 128, Velocity::FULL),
            IntervalProjectionInput::Interval {
                interval: ProjectionInterval::new(MusicalTick::new(1), MusicalTick::new(2))
                    .unwrap(),
                payload: intent(2, None),
            },
            IntervalProjectionInput::Omitted(intent(3, None)),
            note(&plan, 4, 128, 256, Velocity::FULL),
        ],
        30000.0,
    );
    assert_eq!(
        result
            .references()
            .iter()
            .map(Option::is_some)
            .collect::<Vec<_>>(),
        [true, false, false, true]
    );
    assert_eq!(result.stream().events().len(), 4);
    for disposition in result.projection().dispositions() {
        let source = match disposition {
            IntervalProjectionDisposition::Interval(note) => note.payload(),
            IntervalProjectionDisposition::Collapsed(note) => note.payload(),
            IntervalProjectionDisposition::Omitted(note) => note,
        };
        assert_eq!(source.target_reads.get(), 1);
    }
    assert_eq!(
        result
            .event_inputs()
            .iter()
            .map(|i| i.note_input().unwrap().get())
            .collect::<Vec<_>>(),
        [0, 0, 3, 3]
    );
    let empty = build(&plan, vec![], 3000.0);
    assert!(empty.references().is_empty());
    assert!(empty.stream().events().is_empty());
    let omitted = build(
        &plan,
        vec![IntervalProjectionInput::Omitted(intent(1, None))],
        3000.0,
    );
    assert_eq!(omitted.references(), [None]);
    assert!(omitted.stream().events().is_empty());
    let collapsed = build(
        &plan,
        vec![IntervalProjectionInput::Interval {
            interval: ProjectionInterval::new(MusicalTick::new(1), MusicalTick::new(2)).unwrap(),
            payload: intent(1, None),
        }],
        30000.0,
    );
    assert_eq!(collapsed.references(), [None]);
    assert!(collapsed.stream().events().is_empty());
}

#[test]
fn declared_exact_tick_tie_order_can_change_the_audible_steal_result() {
    let plan = plan(
        HeldNoteCount::measured(1),
        StealingPolicy::Oldest {
            fade: FrameCount::new(128),
        },
    );
    let soft = Velocity::new(0.25).unwrap();
    let loud = Velocity::new(0.75).unwrap();
    let a_first = build(
        &plan,
        vec![note(&plan, 1, 1, 200, soft), note(&plan, 2, 1, 240, loud)],
        3000.0,
    );
    let b_first = build(
        &plan,
        vec![note(&plan, 2, 1, 240, loud), note(&plan, 1, 1, 200, soft)],
        3000.0,
    );
    let (a, a_steals) = render(&plan, a_first.stream(), &[256]);
    let (b, b_steals) = render(&plan, b_first.stream(), &[256]);
    assert_eq!(a_steals, 1);
    assert_eq!(b_steals, 1);
    assert_ne!(a, b);
}

#[test]
fn full_keys_include_namespaces_and_duplicates_are_refused_even_when_omitted() {
    let plan = plan(HeldNoteCount::measured(2), StealingPolicy::None);
    let duplicate = projection(
        vec![
            IntervalProjectionInput::Omitted(intent(7, None)),
            IntervalProjectionInput::Omitted(intent(7, None)),
        ],
        3000.0,
    );
    assert!(
        matches!(admit_projected_notes(&plan, duplicate, limits()), Err(ExactNoteBuildError::Duplicate { first, duplicate }) if first.get() == 0 && duplicate.get() == 1)
    );
    let mut foreign_namespace = intent(7, None);
    foreign_namespace.logical.namespace = Namespace(2);
    let result = build(
        &plan,
        vec![
            IntervalProjectionInput::Omitted(intent(7, None)),
            IntervalProjectionInput::Omitted(foreign_namespace),
        ],
        3000.0,
    );
    assert_eq!(result.references(), [None, None]);
}

#[test]
fn bindings_rates_and_composite_bookkeeping_limits_refuse_before_a_stream_escapes() {
    let plan = plan(HeldNoteCount::measured(2), StealingPolicy::None);
    let missing = projection(
        vec![IntervalProjectionInput::Interval {
            interval: ProjectionInterval::new(MusicalTick::new(0), MusicalTick::new(128)).unwrap(),
            payload: intent(1, None),
        }],
        3000.0,
    );
    assert!(
        matches!(admit_projected_notes(&plan,missing,limits()),Err(ExactNoteBuildError::MissingTarget {input}) if input.get()==0)
    );
    let other = self::plan(HeldNoteCount::measured(2), StealingPolicy::None);
    let foreign = projection(
        vec![IntervalProjectionInput::Omitted(intent(
            1,
            Some(target(&other, Velocity::FULL)),
        ))],
        3000.0,
    );
    assert!(matches!(
        admit_projected_notes(&plan, foreign, limits()),
        Err(ExactNoteBuildError::ForeignTarget { .. })
    ));
    let rate = project_intervals::<Intent>(
        TempoMap::new(
            Bpm::new(3000.0).unwrap(),
            &[],
            SampleRate::new(96000.0).unwrap(),
        )
        .unwrap(),
        vec![],
        ProjectionLimits {
            inputs: ProjectionInputCount::new(0),
            work: ProjectionWork::new(1),
        },
    )
    .unwrap();
    assert!(matches!(
        admit_projected_notes(&plan, rate, limits()),
        Err(ExactNoteBuildError::SampleRate { .. })
    ));
    let input = || {
        projection(
            vec![
                note(&plan, 1, 0, 128, Velocity::FULL),
                IntervalProjectionInput::Omitted(intent(3, None)),
                note(&plan, 2, 32, 192, Velocity::FULL),
            ],
            3000.0,
        )
    };
    assert!(
        matches!(admit_projected_notes(&plan,input(),ExactNoteBuildLimits {events:ExactNoteEventCount::new(3),..limits()}),Err(ExactNoteBuildError::Events {required,capacity}) if required.get()==4 && capacity.get()==3)
    );
    assert!(
        matches!(admit_projected_notes(&plan,input(),ExactNoteBuildLimits {work:ProjectionWork::new(23),..limits()}),Err(ExactNoteBuildError::Work {capacity}) if capacity.get()==23)
    );
    assert_eq!(
        admit_projected_notes(
            &plan,
            input(),
            ExactNoteBuildLimits {
                work: ProjectionWork::new(24),
                ..limits()
            }
        )
        .unwrap()
        .work()
        .get(),
        24
    );
}

#[test]
fn existing_exact_admission_refusals_retain_edge_origins_and_leave_a_runtime_stream_usable() {
    let plan = plan(HeldNoteCount::measured(2), StealingPolicy::None);
    let (mut control, _renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let dense = projection(
        (0..512)
            .map(|i| note(&plan, i, 0, 1, Velocity::FULL))
            .collect(),
        3000.0,
    );
    let Err(ExactNoteBuildError::Admission(failure)) =
        admit_projected_notes(&plan, dense, limits())
    else {
        panic!("density must refuse")
    };
    assert_eq!(failure.event_inputs().len(), 1024);
    assert_eq!(failure.event_inputs()[0].note_input().unwrap().get(), 0);
    assert_eq!(failure.event_inputs()[512].note_input().unwrap().get(), 0);
    let valid = build(&plan, vec![note(&plan, 1, 0, 128, Velocity::FULL)], 3000.0);
    assert!(CompiledEventScheduler::prepare_exact(&mut control, valid.stream()).is_ok());
}
