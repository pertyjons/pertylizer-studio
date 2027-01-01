//! Exact profile bounds for the explicitly enabled selector, over a valid playable graph.
use super::*;
use perty_engine::{
    quantities::{SamplerSelectionWork, SamplerZoneCount},
    sample::{
        PitchTracking, PlayDirection, PlaybackRegion, PreparedSample, SampleFrame, SampleMap,
        SampleMapRef, SampleRef, SampleZone, SamplerPlayMode,
        selection::{SelectionLimits, SelectionRequirements},
    },
    tuning::PreparedTuning,
};

pub(super) fn cases(host: &HostProfile) -> Vec<(ResourceField, GraphIr, HostProfile)> {
    let region = PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(128)).unwrap();
    let zone = SampleZone::new(
        SampleRef::new(0),
        perty_engine::quantities::MidiNote::MIN,
        region,
    );
    let map = SampleMap::first_match(vec![zone; 2]);
    let requested = SelectionRequirements::for_map(&map).unwrap();
    let envelope = NodeId::new(17);
    let amp = NodeId::new(18);
    let ir = GraphIr::builder()
        .sample(
            PreparedSample::prepare(
                vec![0.25; 128],
                ChannelLayout::Mono,
                host.capabilities().sample_rate(),
            )
            .unwrap(),
        )
        .sample_map(map)
        .node(
            SOURCE,
            IrNodeKind::Sampler {
                map: SampleMapRef::new(0),
                pitch_tracking: PitchTracking::Follow,
                fine_tune: perty_engine::quantities::Cents::ZERO,
                level: perty_engine::quantities::Gain::UNITY,
                velocity_sensitivity: NormalizedValue::FULL,
                start_offset: NormalizedValue::ZERO,
                play_mode: SamplerPlayMode::Sustain,
                direction: PlayDirection::Forward,
            },
            ExecutionScope::Voice,
        )
        .node(
            envelope,
            IrNodeKind::Envelope {
                attack: perty_engine::quantities::Seconds::ZERO,
                decay: perty_engine::quantities::Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: perty_engine::quantities::Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (envelope, PortId::FIRST),
            (amp, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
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
    let full = SelectionLimits::new(
        requested.zones(),
        requested.work(),
        requested.scratch(),
        requested.prepared_map_bytes().unwrap(),
    )
    .unwrap();
    let _baseline = compile(&ir, &RenderConfig::new(host.with_sampler_selection(full)))
        .into_plan()
        .expect("exact selector limits admit a valid graph");
    [
        ResourceField::SamplerSelectionZones,
        ResourceField::SamplerSelectionWork,
        ResourceField::SamplerSelectionPreparedBytes,
        ResourceField::SamplerSelectionScratchBytes,
    ]
    .map(|field| {
        let limits = SelectionLimits::new(
            if field == ResourceField::SamplerSelectionZones {
                SamplerZoneCount::measured(requested.zones().get() - 1)
            } else {
                requested.zones()
            },
            if field == ResourceField::SamplerSelectionWork {
                SamplerSelectionWork::measured(requested.work().get() - 1)
            } else {
                requested.work()
            },
            if field == ResourceField::SamplerSelectionScratchBytes {
                PreparedBytes::measured(requested.scratch().get() - 1)
            } else {
                requested.scratch()
            },
            if field == ResourceField::SamplerSelectionPreparedBytes {
                PreparedBytes::measured(requested.prepared_map_bytes().unwrap().get() - 1)
            } else {
                requested.prepared_map_bytes().unwrap()
            },
        )
        .unwrap();
        (field, ir.clone(), host.with_sampler_selection(limits))
    })
    .into()
}
