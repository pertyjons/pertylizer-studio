use super::*;
use crate::{
    ir::{ExecutionScope, IrNodeKind, NodeId, PortId, SignalDomain},
    profile::{MemoryLimits, RenderLimits},
    quantities::{Amplitude, ChannelLayout, MidiNote, NormalizedValue, PreparedBytes, SampleRate},
    sample::{
        PlayDirection, PlayMode, PlaybackRegion, PreparedSample, SampleFrame, SampleMap,
        SampleMapRef, SampleRef, SampleZone,
    },
    time::FrameCount,
    tuning::PreparedTuning,
};

pub(super) fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap()
}
pub(super) fn sample() -> PreparedSample {
    PreparedSample::prepare(
        vec![0.25; 64],
        ChannelLayout::Mono,
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap()
}
pub(super) fn zone() -> SampleZone {
    SampleZone::new(
        SampleRef::new(0),
        MidiNote::new(60).unwrap(),
        PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(64)).unwrap(),
    )
}
pub(super) fn sampler(map: SampleMapRef) -> IrNodeKind {
    IrNodeKind::Sampler {
        pitch_tracking: crate::sample::PitchTracking::Follow,
        fine_tune: crate::quantities::Cents::ZERO,
        map,
        level: Amplitude::UNITY,
        velocity_sensitivity: NormalizedValue::FULL,
        start_offset: NormalizedValue::ZERO,
        play_mode: PlayMode::Sustain,
        direction: PlayDirection::Forward,
    }
}
pub(super) fn graph(map: SampleMap) -> GraphIr {
    graph_from(map, PortId::FIRST)
}
pub(super) fn graph_from(map: SampleMap, source_port: PortId) -> GraphIr {
    GraphIr::builder()
        .sample(sample())
        .sample_map(map)
        .node(
            NodeId::new(1),
            sampler(SampleMapRef::new(0)),
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), source_port),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
pub(super) fn limited(cap: PreparedBytes) -> HostProfile {
    let profile = profile();
    let limits = profile.limits();
    let memory = limits.memory();
    let limits = RenderLimits::new(
        limits.stream(),
        limits.graph(),
        limits.voices(),
        limits.events(),
        limits.observation(),
        limits.mixing(),
        MemoryLimits::new(
            cap,
            memory.mutable_state_bytes(),
            memory.buffer_scratch_bytes(),
        )
        .unwrap(),
        limits.script(),
        limits.recording(),
        limits.cost(),
    )
    .unwrap();
    HostProfile::new(profile.capabilities(), limits).unwrap()
}

// This fixture has no tuning/script/program payload. The row's declared renderer
// storage is counted from held records, input bindings, PCM, map/zone layouts and latency data.
fn held_renderer_prepared_bytes(plan: &crate::plan::CompiledPlan) -> PreparedBytes {
    assert!(plan.prepared_tunings().is_empty());
    assert!(plan.prepared_scripts().is_empty());
    let records = plan.prepared_nodes().len() as u64 * size_of::<PreparedNode>() as u64;
    let inputs = plan
        .ops()
        .iter()
        .filter(|op| matches!(op, PlanOp::Node(_)))
        .count() as u64
        * crate::plan::NodeStep::input_bytes();
    let pcm = plan
        .prepared_samples()
        .iter()
        .map(PreparedSample::prepared_bytes)
        .sum::<u64>();
    let maps = plan
        .prepared_sampler_maps()
        .iter()
        .map(|map| map.retained_bytes().get())
        .sum::<u64>();
    PreparedBytes::measured(records + inputs + pcm + maps + plan.path_latencies().prepared_bytes())
}
pub(super) fn immutable(outcome: &CompileOutcome) -> PreparedBytes {
    let ResourceAmount::Bytes(bytes) = outcome
        .report()
        .row(ResourceField::PreparedImmutableBytes)
        .unwrap()
        .requested()
    else {
        panic!("immutable byte row");
    };
    bytes
}

#[test]
fn map_storage_is_charged_before_lowering_and_the_exact_singleton_limit_fits() {
    let ir = graph(SampleMap::new(vec![zone()]));
    let baseline = compile(&ir, &RenderConfig::new(profile()));
    let reported = immutable(&baseline);
    let plan = baseline.into_plan().unwrap();
    let held = held_renderer_prepared_bytes(&plan);
    assert_eq!(
        reported, held,
        "the reported row includes actual held map storage"
    );
    let map_addition = ir.sampler_map_bytes();
    assert!(map_addition.get() > 0);
    assert!(
        compile(&ir, &RenderConfig::new(limited(held)))
            .into_plan()
            .is_ok()
    );
    // A counterfactual row omitting the extra map bytes would fit this limit.
    let without_map = PreparedBytes::limit(held.get() - map_addition.get()).unwrap();
    let issued = std::cell::Cell::new(false);
    let refused = compile_with_issuer(
        &ir,
        &RenderConfig::new(limited(without_map)),
        ArenaPolicy::Reuse,
        || {
            issued.set(true);
            issue_plan_id()
        },
    );
    assert!(
        !issued.get(),
        "the map builder runs only after plan identity issuance"
    );
    assert!(matches!(
        refused.into_plan(),
        Err(CompileError::LimitExceeded {
            field: ResourceField::PreparedImmutableBytes,
            ..
        })
    ));
    // Structural refusal returns the FIRST preflight report, before the latency rebuild.
    let invalid = graph_from(SampleMap::new(vec![zone()]), PortId::new(99));
    let invalid = compile(&invalid, &RenderConfig::new(profile()));
    assert!(matches!(
        invalid.plan(),
        Err(CompileError::UnknownPort { .. })
    ));
    assert_eq!(
        immutable(&invalid),
        PreparedBytes::measured(held.get() - plan.path_latencies().prepared_bytes()),
        "initial refusal report retains map charge before latency analysis"
    );
}

#[test]
fn unsupported_zone_storage_can_refuse_before_the_named_lowering_refusal() {
    let one = graph(SampleMap::new(vec![zone()]));
    let two = graph(SampleMap::new(vec![zone(), zone()]));
    let one_plan = compile(&one, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap();
    let one_limit = held_renderer_prepared_bytes(&one_plan);
    let bounded = limited(one_limit);
    assert!(
        compile(&one, &RenderConfig::new(bounded))
            .into_plan()
            .is_ok()
    );
    assert!(two.sampler_map_bytes() > one.sampler_map_bytes());
    assert!(matches!(
        compile(&two, &RenderConfig::new(profile())).into_plan(),
        Err(CompileError::MapBeyondOneZone { zones: 2, .. })
    ));
    let issued = std::cell::Cell::new(false);
    let refused = compile_with_issuer(
        &two,
        &RenderConfig::new(bounded),
        ArenaPolicy::Reuse,
        || {
            issued.set(true);
            issue_plan_id()
        },
    );
    assert!(!issued.get());
    assert!(matches!(
        refused.into_plan(),
        Err(CompileError::LimitExceeded {
            field: ResourceField::PreparedImmutableBytes,
            ..
        })
    ));
}

#[test]
fn missing_maps_are_rejected_at_ir_construction() {
    let result = GraphIr::builder()
        .sample(sample())
        .sample_map(SampleMap::new(vec![zone()]))
        .node(
            NodeId::new(1),
            sampler(SampleMapRef::new(0)),
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            sampler(SampleMapRef::new(9)),
            ExecutionScope::Global,
        )
        .build();
    assert!(
        matches!(result, Err(crate::ir::IrError::UnknownSampleMap { node, map })
        if node == NodeId::new(2) && map == SampleMapRef::new(9))
    );
}

#[test]
fn one_authored_map_gets_separate_prepared_roots_for_each_sampler_scope() {
    let global = PreparedTuning::equal_temperament().unwrap();
    let instance =
        PreparedTuning::prepare(&crate::tuning::TuningTable::equal_temperament_19()).unwrap();
    let root = MidiNote::new(60).unwrap();
    assert_ne!(global.frequency_of(root), instance.frequency_of(root));
    let ir = GraphIr::builder()
        .sample(sample())
        .sample_map(SampleMap::new(vec![zone()]))
        .node(
            NodeId::new(1),
            sampler(SampleMapRef::new(0)),
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            sampler(SampleMapRef::new(0)),
            ExecutionScope::InstrumentInstance,
        )
        .node(NodeId::new(3), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Global, global.clone())
        .tuning(ExecutionScope::InstrumentInstance, instance.clone())
        .build()
        .unwrap();
    let stereo = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let plan = compile(&ir, &RenderConfig::new(stereo))
        .into_plan()
        .unwrap();
    assert_eq!(plan.prepared_samples().len(), 1);
    assert_eq!(plan.prepared_sampler_maps().len(), 2);
    let map_of = |id: NodeId| {
        let (_, _, slot) = plan
            .authored_steps()
            .iter()
            .find(|(node, _, _)| *node == id)
            .unwrap();
        let PreparedNode::Sampler { map, .. } = plan.prepared_for_node(*slot).unwrap() else {
            panic!("sampler");
        };
        assert_eq!(map.plan(), plan.id());
        *map
    };
    let global_map = map_of(NodeId::new(1));
    let instance_map = map_of(NodeId::new(2));
    assert_ne!(global_map, instance_map);
    assert_eq!(
        plan.sampler_map_resources()
            .zone_zero(global_map)
            .unwrap()
            .root_frequency(),
        global.frequency_of(root)
    );
    assert_eq!(
        plan.sampler_map_resources()
            .zone_zero(instance_map)
            .unwrap()
            .root_frequency(),
        instance.frequency_of(root)
    );
    let held = plan
        .prepared_sampler_maps()
        .iter()
        .map(|map| map.retained_bytes().get())
        .sum::<u64>();
    assert_eq!(
        ir.sampler_map_bytes().get() + 2 * size_of::<crate::plan::SampleSlot>() as u64,
        held
    );
}

#[test]
fn selector_limits_refuse_before_even_issuing_a_plan_identity() {
    use crate::sample::selection::{SelectionLimits, SelectionRequirements};
    let map = SampleMap::first_match(vec![zone(), zone()]);
    let required = SelectionRequirements::for_map(&map).unwrap();
    let ir = graph(map);
    let work_short = profile().with_sampler_selection(
        SelectionLimits::new(
            required.zones(),
            crate::quantities::SamplerSelectionWork::measured(required.work().get() - 1),
            required.scratch(),
            required.prepared_map_bytes().unwrap(),
        )
        .unwrap(),
    );
    for (host, expected) in [
        (profile(), ResourceField::SamplerSelectionZones),
        (work_short, ResourceField::SamplerSelectionWork),
    ] {
        let issued = std::cell::Cell::new(false);
        let refused =
            compile_with_issuer(&ir, &RenderConfig::new(host), ArenaPolicy::Reuse, || {
                issued.set(true);
                issue_plan_id()
            });
        assert!(
            !issued.get(),
            "selection refusal must precede lowering and identity issuance"
        );
        assert!(
            matches!(refused.into_plan(), Err(CompileError::LimitExceeded { field, .. }) if field == expected)
        );
    }
}
