use super::*;
use crate::{
    compile::{RenderConfig, compile},
    ir::{ExecutionScope, GraphIr, IrNodeKind, PortId, SignalDomain},
    profile::HostProfile,
    quantities::{Amplitude, NormalizedValue, PreparedBytes},
    sample::{
        PlayDirection, PlayMode, PlaybackRegion, PreparedSample, SampleFrame, SampleMap,
        SampleMapRef, SampleRef, SampleZone,
    },
};
fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap()
}
fn sampler_plan() -> CompiledPlan {
    let sample = PreparedSample::prepare(
        vec![0.25; 64],
        ChannelLayout::Mono,
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let zone = SampleZone::new(
        SampleRef::new(0),
        crate::quantities::MidiNote::new(60).unwrap(),
        PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(64)).unwrap(),
    );
    let ir = GraphIr::builder()
        .sample(sample)
        .sample_map(SampleMap::new(vec![zone]))
        .node(
            NodeId::new(1),
            IrNodeKind::Sampler {
                pitch_tracking: crate::sample::PitchTracking::Follow,
                fine_tune: crate::quantities::Cents::ZERO,
                map: SampleMapRef::new(0),
                level: Amplitude::UNITY,
                velocity_sensitivity: NormalizedValue::FULL,
                start_offset: NormalizedValue::ZERO,
                play_mode: PlayMode::Sustain,
                direction: PlayDirection::Forward,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    compile(&ir, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap()
}
#[test]
fn host_table_charge_includes_map_headers_and_nested_zone_payloads() {
    let mut plan = sampler_plan();
    let with_maps = plan.host_table_bytes().unwrap();
    let maps = std::mem::take(&mut plan.prepared_sampler_maps);
    let without_maps = plan.host_table_bytes().unwrap();
    assert_eq!(
        with_maps - without_maps,
        maps.iter()
            .map(|map| map.retained_bytes().get())
            .sum::<u64>()
    );
}
#[test]
fn map_bank_alone_refuses_both_continuation_paths_without_relying_on_pcm() {
    // Fault injection isolates the new proof classification from PCM and node-kind guards.
    let source = sampler_plan();
    let ir = GraphIr::builder().build().unwrap();
    let mut empty = compile(&ir, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap();
    let bytes = PreparedBytes::measured(u64::MAX);
    let records = crate::quantities::RecordCount::measured(4096);
    assert!(empty.prepare_exact_continuation(&empty, bytes).is_ok());
    assert!(
        empty
            .prepare_structural_continuation(&empty, bytes, records)
            .is_ok()
    );
    assert!(empty.prepared_samples.is_empty());
    empty.prepared_sampler_maps = source.prepared_sampler_maps;
    assert_eq!(
        empty.prepare_exact_continuation(&empty, bytes).unwrap_err(),
        ContinuationError::Plan
    );
    assert_eq!(
        empty
            .prepare_structural_continuation(&empty, bytes, records)
            .unwrap_err(),
        ContinuationError::Plan
    );
}
