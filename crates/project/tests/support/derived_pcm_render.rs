//! Synthetic one-zone Core consumer, not a saved-project lowerer.
use perty_engine::{
    compile::{RenderConfig, compile},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain,
    },
    profile::HostProfile,
    publish::PublicationArbiter,
    quantities::{
        Amplitude, Cents, ChannelLayout, EventCount, HeldNoteCount, MidiNote, NormalizedValue,
        SampleRate, Seconds, Velocity,
    },
    render::AudioBlockMut,
    sample::{
        PitchTracking, PlayDirection, PlaybackRegion, PreparedSample, SampleFrame, SampleMap,
        SampleMapRef, SampleRef, SampleZone, SamplerPlayMode,
        selection::{SelectionLimits, SelectionRequirements},
    },
    schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent},
    stream::StreamControl,
    time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor},
    tuning::PreparedTuning,
};
use perty_project::assets::DerivedPcm;

pub fn render(data: &DerivedPcm) -> Vec<f32> {
    let rate = SampleRate::new(data.profile().rate().as_f32()).unwrap();
    let region = PlaybackRegion::new(
        SampleFrame::FIRST,
        SampleFrame::new(u32::try_from(data.frames().as_usize()).unwrap()),
    )
    .unwrap();
    let map = SampleMap::first_match(vec![SampleZone::new(
        SampleRef::new(0),
        MidiNote::new(69).unwrap(),
        region,
    )]);
    let req = SelectionRequirements::for_map(&map).unwrap();
    let host = HostProfile::harness(rate, FrameCount::new(256), ChannelLayout::Mono)
        .unwrap()
        .with_sampler_selection(
            SelectionLimits::new(
                req.zones(),
                req.work(),
                req.scratch(),
                req.prepared_map_bytes().unwrap(),
            )
            .unwrap(),
        );
    let sampler = NodeId::new(1);
    let envelope = NodeId::new(2);
    let amp = NodeId::new(3);
    let output = NodeId::new(4);
    let ir = GraphIr::builder()
        .sample(
            PreparedSample::prepare(data.interleaved().to_vec(), ChannelLayout::Mono, rate)
                .unwrap(),
        )
        .sample_map(map)
        .node(
            sampler,
            IrNodeKind::Sampler {
                map: SampleMapRef::new(0),
                pitch_tracking: PitchTracking::Fixed,
                fine_tune: Cents::ZERO,
                level: Amplitude::UNITY,
                velocity_sensitivity: NormalizedValue::FULL,
                start_offset: NormalizedValue::ZERO,
                play_mode: SamplerPlayMode::OneShot,
                direction: PlayDirection::Forward,
            },
            ExecutionScope::Voice,
        )
        .node(
            envelope,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (sampler, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (envelope, PortId::FIRST),
            (amp, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (sampler, PortId::FIRST),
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
                simultaneous_notes: HeldNoteCount::measured(1),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    let slot = plan.resolve_note(envelope).unwrap();
    let events = [PlanEvent::new(
        PlanPosition::ZERO,
        CompiledPayload::NoteOn {
            slot,
            key: MidiNote::new(69).unwrap(),
            velocity: Velocity::FULL,
        },
    )];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let (mut control, mut renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&host).unwrap();
    let count = usize::try_from(3 * QUANTUM_FRAMES).unwrap();
    let mut output = vec![0.0; count];
    scheduler
        .render(
            &mut renderer,
            &mut arbiter,
            AudioBlockMut::new(&mut output, count, ChannelLayout::Mono).unwrap(),
        )
        .unwrap();
    output.split_off(usize::try_from(QUANTUM_FRAMES).unwrap())
}
