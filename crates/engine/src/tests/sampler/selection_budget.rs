//! Full admission/preparation/render witnesses for two selected samplers sharing one authored map.
use super::*;
use crate::{
    quantities::{PreparedBytes, SamplerSelectionWork, SamplerZoneCount},
    report::{ResourceAmount, ResourceField},
    sample::selection::{SelectionLimits, SelectionRequirements},
};
const SECOND: NodeId = NodeId::new(5);
const MIX: NodeId = NodeId::new(6);
const DOWNMIX: NodeId = NodeId::new(7);
const SECOND_AMP: NodeId = NodeId::new(8);
fn graph() -> (GraphIr, SelectionRequirements) {
    let map = SampleMap::first_match(vec![
        zone(SampleRef::new(0), None).selected_by_keys(KeyRange::new(key(60), key(61)).unwrap()),
        zone(SampleRef::new(1), None).selected_by_keys(KeyRange::new(key(62), key(64)).unwrap()),
    ]);
    let required = SelectionRequirements::for_map(&map).unwrap();
    let sampler = IrNodeKind::Sampler {
        map: SampleMapRef::new(0),
        pitch_tracking: crate::sample::PitchTracking::Follow,
        fine_tune: crate::quantities::Cents::ZERO,
        level: crate::quantities::Gain::UNITY,
        velocity_sensitivity: NormalizedValue::FULL,
        start_offset: NormalizedValue::ZERO,
        play_mode: SamplerPlayMode::Sustain,
        direction: PlayDirection::Forward,
    };
    let mut builder = GraphIr::builder();
    for value in [0.25, -0.5] {
        builder = builder.sample(
            PreparedSample::prepare(
                vec![value; FRAMES],
                ChannelLayout::Mono,
                SampleRate::new(48_000.0).unwrap(),
            )
            .unwrap(),
        );
    }
    let ir = builder
        .sample_map(map)
        .node(SAMPLER, sampler, ExecutionScope::Voice)
        .node(SECOND, sampler, ExecutionScope::Voice)
        .node(MIX, IrNodeKind::Mix, ExecutionScope::Global)
        .node(
            DOWNMIX,
            IrNodeKind::StereoToMono { side: None },
            ExecutionScope::Global,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(SECOND_AMP, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SAMPLER, PortId::FIRST),
            (MIX, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND, PortId::FIRST),
            (MIX, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SAMPLER, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (DOWNMIX, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (MIX, PortId::FIRST),
            (DOWNMIX, PortId::FIRST),
            SignalDomain::Audio,
        )
        // Both unused amplifier outputs bind the sources into the played envelope's
        // island. The global sum reads samplers directly so release tails remain audible.
        .connect(
            (SECOND, PortId::FIRST),
            (SECOND_AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (SECOND_AMP, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .tuning(ExecutionScope::Voice, twelve_tet())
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
    (ir, required)
}
fn host(required: SelectionRequirements, short: Option<ResourceField>) -> HostProfile {
    let zones = required.zones().get().checked_mul(2).unwrap();
    let work = required.work().get().checked_mul(2).unwrap();
    let prepared = required
        .prepared_map_bytes()
        .unwrap()
        .get()
        .checked_mul(2)
        .unwrap();
    let scratch = required.scratch().get();
    profile().with_sampler_selection(
        SelectionLimits::new(
            SamplerZoneCount::measured(
                zones - u32::from(short == Some(ResourceField::SamplerSelectionZones)),
            ),
            SamplerSelectionWork::measured(
                work - u64::from(short == Some(ResourceField::SamplerSelectionWork)),
            ),
            PreparedBytes::measured(
                scratch - u64::from(short == Some(ResourceField::SamplerSelectionScratchBytes)),
            ),
            PreparedBytes::measured(
                prepared - u64::from(short == Some(ResourceField::SamplerSelectionPreparedBytes)),
            ),
        )
        .unwrap(),
    )
}
#[test]
fn two_nodes_sharing_one_authored_map_pay_both_preparations_and_only_peak_scratch() {
    let (ir, required) = graph();
    let outcome = compile(&ir, &RenderConfig::new(host(required, None)));
    assert_eq!(
        outcome
            .report()
            .row(ResourceField::SamplerSelectionScratchBytes)
            .unwrap()
            .requested(),
        ResourceAmount::Bytes(required.scratch())
    );
    let plan = outcome.into_plan().unwrap();
    assert_eq!(plan.prepared_sampler_maps().len(), 2);
    assert_eq!(
        plan.prepared_samples().len(),
        2,
        "PCM is shared while resolved maps retain separate owners"
    );
    let actual: u64 = plan
        .prepared_sampler_maps()
        .iter()
        .map(|map| map.retained_bytes().get())
        .sum();
    assert_eq!(actual, required.prepared_map_bytes().unwrap().get() * 2);
    let pcm: u64 = plan
        .prepared_samples()
        .iter()
        .map(PreparedSample::prepared_bytes)
        .sum();
    assert_eq!(
        ir.sample_bytes() + ir.sampler_map_bytes().get(),
        pcm + actual
    );
    let (output, misses) = render_reporting(
        &plan,
        &[
            note(&plan, 60, 0, 8),
            note(&plan, 62, 16, 8),
            note(&plan, 65, 32, 8),
        ],
        2,
    );
    assert_eq!(&output[..8], &[0.5; 8]);
    assert_eq!(&output[16..24], &[-1.0; 8]);
    assert!(output[32..].iter().all(|sample| *sample == 0.0));
    assert_eq!(misses, 2);
    for field in [
        ResourceField::SamplerSelectionZones,
        ResourceField::SamplerSelectionWork,
        ResourceField::SamplerSelectionPreparedBytes,
        ResourceField::SamplerSelectionScratchBytes,
    ] {
        assert!(
            matches!(compile(&ir, &RenderConfig::new(host(required, Some(field)))).into_plan(), Err(CompileError::LimitExceeded { field: actual, .. }) if actual == field)
        );
    }
}
