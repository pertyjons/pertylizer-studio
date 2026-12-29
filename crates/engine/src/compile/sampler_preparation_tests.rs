//! Sampler maps through real compilation.
use super::sampler_map_tests::{graph, profile, sample, sampler, zone};
use super::*;
use crate::{
    ir::{ExecutionScope, NoteProducerDeclaration, SignalDomain},
    quantities::{NormalizedValue, SampleRate, SamplerSelectionWork, SamplerZoneCount, Seconds},
    sample::{
        SampleMap, SampleMapRef, SampleRef,
        selection::{SelectionLimits, SelectionRequirements},
    },
};

pub(super) fn fixture_with_policy(
    selection: bool,
) -> (GraphIr, HostProfile, SelectionRequirements) {
    let key = |raw| crate::quantities::MidiNote::new(raw).unwrap();
    let first = zone().selected_by_keys(crate::sample::KeyRange::new(key(60), key(61)).unwrap());
    let second = crate::sample::SampleZone::new(SampleRef::new(1), first.root(), first.region())
        .selected_by_keys(crate::sample::KeyRange::new(key(62), key(64)).unwrap());
    let map = if selection {
        SampleMap::first_match(vec![first, second])
    } else {
        SampleMap::new(vec![first])
    };
    let requirements = SelectionRequirements::for_map(&map).unwrap();
    let voice = ExecutionScope::Voice;
    let global = ExecutionScope::Global;
    let mut builder = GraphIr::builder()
        .sample(sample())
        .sample(
            crate::sample::PreparedSample::prepare(
                vec![-0.5; 64],
                ChannelLayout::Mono,
                SampleRate::new(48_000.0).unwrap(),
            )
            .unwrap(),
        )
        .sample_map(map);
    for id in [1, 2] {
        builder = builder.node(NodeId::new(id), sampler(SampleMapRef::new(0)), voice);
    }
    builder = builder
        .node(NodeId::new(3), IrNodeKind::Mix, global)
        .node(NodeId::new(4), IrNodeKind::Output, global)
        .node(
            NodeId::new(5),
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            voice,
        );
    for (source, amp) in [(1, 6), (2, 7)] {
        builder = builder
            .node(NodeId::new(amp), IrNodeKind::Amplifier, voice)
            .connect(
                (NodeId::new(source), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(source), PortId::FIRST),
                (NodeId::new(amp), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(5), PortId::FIRST),
                (NodeId::new(amp), crate::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            );
    }
    let ir = builder
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: crate::quantities::HeldNoteCount::measured(1),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: crate::quantities::HeldNoteCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let host = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
    .with_sampler_selection(
        SelectionLimits::new(
            SamplerZoneCount::measured(requirements.zones().get() * 2),
            SamplerSelectionWork::measured(requirements.work().get() * 2),
            requirements.scratch(),
            PreparedBytes::measured(requirements.prepared_map_bytes().unwrap().get() * 2),
        )
        .unwrap(),
    );
    (ir, host, requirements)
}
#[test]
fn legacy_multizone_map_is_refused() {
    let ir = graph(SampleMap::new(vec![zone(), zone()]));
    let refused = compile(&ir, &RenderConfig::new(profile()));
    assert!(matches!(
        refused.plan(),
        Err(CompileError::MapBeyondOneZone { zones: 2, .. })
    ));
}

mod owner_matrix;
