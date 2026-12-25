use super::*;
use crate::{
    compile::{RenderConfig, compile, resource_original as counters},
    profile::HostProfile,
    quantities::{ChannelLayout, MidiNote, NormalizedValue},
    sample::{PlaybackRegion, SampleFrame, SampleRef, SampleZone},
    tests::render_allocation::measure_allocations,
};
const ANALYSIS_ROLES: [&str; 13] = [
    "resource identities",
    "resource islands",
    "resource summaries",
    "resource voice sources",
    "resource parents",
    "resource summary positions",
    "resource tuning set",
    "resource sample set",
    "resource fanout ports",
    "resource modulation targets",
    "resource send scopes",
    "resource input cables",
    "resource boundary sources",
];
const WORKSPACE_ROLES: [&str; 9] = [
    "node kinds",
    "logical Scripts",
    "derived identities",
    "logical identities",
    "incoming cables",
    "modulation pending",
    "modulation visited",
    "modulation prepass",
    "normalized Script work",
];
fn profile(layout: ChannelLayout) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        layout,
    )
    .unwrap()
}
fn sampler() -> IrNodeKind {
    IrNodeKind::Sampler {
        pitch_tracking: crate::sample::PitchTracking::Follow,
        fine_tune: crate::quantities::Cents::ZERO,
        map: SampleMapRef::new(0),
        level: Amplitude::UNITY,
        velocity_sensitivity: NormalizedValue::FULL,
        start_offset: NormalizedValue::ZERO,
        play_mode: PlayMode::Sustain,
        direction: PlayDirection::Forward,
    }
}
fn rich_builder(reverse: bool, first_match: bool, different_tuning: bool) -> GraphIrBuilder {
    let tuning = |hz| {
        PreparedTuning::from_frequencies([crate::quantities::Hertz::new(hz).unwrap(); 128]).unwrap()
    };
    let sample = |value| {
        PreparedSample::prepare(
            vec![value; 32],
            ChannelLayout::Mono,
            SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap()
    };
    let zone = |sample| {
        SampleZone::new(
            SampleRef::new(sample),
            MidiNote::new(60).unwrap(),
            PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(32)).unwrap(),
        )
    };
    let zones = vec![zone(0), zone(1), zone(2), zone(0)];
    let mut b = GraphIr::builder()
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(3),
            ..PlanDeclarations::default()
        })
        .sample(sample(0.25))
        .sample(sample(0.25))
        .sample(sample(0.5))
        .sample_map(if first_match {
            SampleMap::first_match(zones)
        } else {
            SampleMap::new(zones)
        })
        .tuning(ExecutionScope::Voice, tuning(440.0))
        .tuning(
            ExecutionScope::Global,
            tuning(if different_tuning { 442.0 } else { 440.0 }),
        );
    let envelope = || IrNodeKind::Envelope {
        attack: Seconds::new(0.0).unwrap(),
        decay: Seconds::new(0.0).unwrap(),
        sustain: NormalizedValue::FULL,
        release: Seconds::new(0.0).unwrap(),
        velocity_sensitivity: NormalizedValue::FULL,
        shaping: crate::voice::EnvelopeShaping::LINEAR,
    };
    let mut nodes = vec![
        (
            1,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        ),
        (
            2,
            IrNodeKind::Sine {
                frequency: Hertz::new(330.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Voice,
        ),
        (3, sampler(), ExecutionScope::Voice),
        (
            4,
            IrNodeKind::Controller {
                kind: crate::controller::ControllerKind::ModWheel,
            },
            ExecutionScope::Global,
        ),
        (
            5,
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        ),
        (6, IrNodeKind::Mix, ExecutionScope::Global),
        (7, IrNodeKind::Output, ExecutionScope::Global),
        (8, envelope(), ExecutionScope::Voice),
        (9, envelope(), ExecutionScope::Global),
        (
            50,
            IrNodeKind::Send {
                level: Amplitude::UNITY,
                muted: false,
            },
            ExecutionScope::Channel(ChannelTag::new(1)),
        ),
        (
            51,
            IrNodeKind::PostFaderSend {
                fader: Amplitude::UNITY,
                pan: crate::controller::BipolarValue::new(0.0).unwrap(),
                muted: false,
                level: Amplitude::UNITY,
            },
            ExecutionScope::Channel(ChannelTag::new(1)),
        ),
        (
            52,
            IrNodeKind::Send {
                level: Amplitude::UNITY,
                muted: false,
            },
            ExecutionScope::Bus(BusTag::new(1)),
        ),
    ];
    let mut edges = vec![
        (1, 3),
        (1, 6),
        (2, 6),
        (3, 6),
        (5, 6),
        (6, 7),
        (1, 6),
        (8, 3),
        (9, 5),
    ];
    if reverse {
        nodes.reverse();
        edges.reverse();
    }
    for (id, kind, scope) in nodes {
        b = b.node(NodeId::new(id), kind, scope);
    }
    for (a, z) in edges {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    for _ in 0..2 {
        b = b.modulate(
            (NodeId::new(4), PortId::FIRST),
            (NodeId::new(3), parameters::SAMPLER_PITCH),
            ModulationDepth::new(ModulationUnit::Semitones, 1.0).unwrap(),
        );
    }
    let script = crate::script::ScriptIdentity::new(
        NodeId::new(900),
        crate::script::ScriptStateId::new(13),
        crate::script::ProjectSeed::new(17),
    )
    .compile_control("out = 0.25", SampleRate::new(48_000.0).unwrap(), &[])
    .unwrap();
    b.script(script, ExecutionScope::Global)
}
fn rich(reverse: bool, first_match: bool, different_tuning: bool) -> GraphIr {
    rich_builder(reverse, first_match, different_tuning)
        .build()
        .unwrap()
}
fn compare(ir: &GraphIr) {
    assert_eq!(ir.tuning_bytes(), ir.tuning_bytes_original());
    assert_eq!(ir.sample_bytes(), ir.sample_bytes_original());
    assert_eq!(ir.max_writes_per_note(), ir.max_writes_per_note_original());
    assert_eq!(ir.peak_fan_out(), ir.peak_fan_out_original());
    assert_eq!(
        ir.modulated_sample_positioned_rows(),
        ir.modulated_sample_positioned_rows_original()
    );
    assert_eq!(ir.steal_expansion(), ir.steal_expansion_original());
    assert_eq!(ir.resources.summaries, ir.island_summaries_original());
    let expected = ir.note_islands_original();
    let actual = ir.note_islands();
    for node in &ir.nodes {
        assert_eq!(
            actual.get(&node.id()).map(|label| label.as_u32()),
            expected.get(&node.id()).copied()
        );
        assert_eq!(ir.node(node.id()), ir.node_original(node.id()));
        assert_eq!(
            ir.sampler_requires_context(node.id()),
            ir.sampler_requires_context_original(node.id())
        );
    }
    let missing = NodeId::new(u32::MAX);
    assert_eq!(ir.node(missing), ir.node_original(missing));
    assert_eq!(
        actual.get(&missing).map(|label| label.as_u32()),
        expected.get(&missing).copied()
    );
    assert_eq!(
        ir.voice_sum_sources(),
        counters::voice_sum_sources_original(ir)
    );
    assert_eq!(
        ir.busiest_send_count(),
        counters::sends_on_the_busiest_channel_original(ir)
    );
    for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        assert_eq!(
            ir.inserted_records(layout),
            counters::inserted_records_upper_bound_original(ir, &profile(layout))
        );
    }
    let info = measure_allocations(|| {
        for node in &ir.nodes {
            let _observed = std::hint::black_box(ir.node(node.id()));
            let _observed = std::hint::black_box(ir.note_islands().get(&node.id()));
            let _observed = std::hint::black_box(ir.sampler_requires_context(node.id()));
        }
        let _observed = std::hint::black_box((
            ir.tuning_bytes(),
            ir.sample_bytes(),
            ir.max_writes_per_note(),
            ir.peak_fan_out(),
            ir.modulated_sample_positioned_rows(),
            ir.steal_expansion(),
            ir.busiest_send_count(),
            ir.voice_sum_sources(),
            ir.inserted_records(ChannelLayout::Stereo),
            ir.prepared_bytes(13),
            ir.mutable_bytes(13, SampleRate::new(48_000.0).unwrap()),
        ));
    });
    assert_eq!(info.count_total, 0);
    assert_eq!(info.count_current, 0);
}
#[test]
fn cached_resources_match_complete_parent_algorithms_for_rich_and_generated_graphs() {
    compare(&GraphIr::default());
    compare(&GraphIr::builder().build().unwrap());
    for reverse in [false, true] {
        for selection in [false, true] {
            for different in [false, true] {
                let ir = rich(reverse, selection, different);
                compare(&ir);
                assert!(ir.tuning_bytes() > 0);
                assert!(ir.sample_bytes() > 0);
                assert_eq!(ir.busiest_send_count().get(), 2);
                assert!(ir.modulated_sample_positioned_rows() > 0);
            }
        }
    }
    assert!(rich(false, false, true).tuning_bytes() > rich(false, false, false).tuning_bytes());
    for case in 0..240 {
        let n = case % 17;
        let mut b = GraphIr::builder().declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(if case % 5 == 0 {
                    u32::MAX
                } else {
                    3
                }),
                simultaneous_holds: EventCount::NONE,
            }],
            stealing: if case % 2 == 0 {
                StealingPolicy::Oldest {
                    fade: FrameCount::new(17),
                }
            } else {
                StealingPolicy::None
            },
            ..PlanDeclarations::default()
        });
        let mut order: Vec<_> = (0..n).collect();
        if case % 2 == 0 {
            order.reverse();
        }
        for i in order {
            b = b.node(
                NodeId::new(i * 17),
                if i % 2 == 0 {
                    IrNodeKind::Silence
                } else {
                    IrNodeKind::Mix
                },
                match i % 3 {
                    0 => ExecutionScope::Voice,
                    1 => ExecutionScope::Global,
                    _ => ExecutionScope::Channel(ChannelTag::new(u16::try_from(i % 2).unwrap())),
                },
            );
        }
        for i in 0..n {
            for _ in 0..2 {
                b = b.connect(
                    (
                        NodeId::new(i * 17),
                        PortId::new(u16::try_from(case % 3).unwrap()),
                    ),
                    (NodeId::new(((i + 1) % n) * 17), PortId::FIRST),
                    SignalDomain::Audio,
                );
            }
        }
        if n > 1 {
            b = b.modulate(
                (NodeId::new(0), PortId::FIRST),
                (NodeId::new(17), ParameterId::FIRST),
                ModulationDepth::new(ModulationUnit::Physical, 1.0).unwrap(),
            );
        }
        compare(&b.build().unwrap());
    }
}
#[test]
fn analysis_quote_and_actual_peak_retention_and_every_reservation_are_bounded() {
    let ir = rich(false, true, true);
    let shape = ir.resource_shape();
    let mut quote = None;
    assert_eq!(
        measure_allocations(|| quote = Some(IrResourceStorageQuote::for_shape(shape).unwrap()))
            .count_total,
        0
    );
    let quote = quote.unwrap();
    let mut retained = None;
    let info =
        measure_allocations(|| retained = Some(resources::Resources::build(&ir, shape).unwrap()));
    assert_eq!(info.count_total, 13);
    assert_eq!(info.bytes_max, quote.construction_backing_bound().get());
    let bytes = retained.as_ref().unwrap().backing_bytes().unwrap();
    assert_eq!(i64::try_from(bytes.get()).unwrap(), info.bytes_current);
    assert_eq!(bytes, quote.retained_backing_bound());
    for after in 0..13 {
        let info = measure_allocations(|| {
            assert!(matches!(
                storage::faults::after(after, || resources::Resources::build(&ir, shape)),
                Err(IrStorageError::Allocation(role)) if role==ANALYSIS_ROLES[after]
            ))
        });
        assert_eq!(info.bytes_current, 0);
        assert_eq!(info.count_current, 0);
    }
    let mut success = None;
    let info = measure_allocations(|| {
        success =
            Some(storage::faults::after(13, || resources::Resources::build(&ir, shape)).unwrap())
    });
    assert_eq!(info.count_total, 13);
    assert_eq!(success.unwrap().backing_bytes().unwrap(), bytes);
    let mut overflow = shape;
    overflow.edges = IrStorageEntries::new(usize::MAX);
    assert!(IrResourceStorageQuote::for_shape(overflow).is_err());
    let mut overflow = shape;
    overflow.nodes = IrStorageEntries::new(usize::MAX);
    assert!(IrResourceStorageQuote::for_shape(overflow).is_err());
    let empty = GraphIr::default();
    assert_eq!(
        measure_allocations(|| {
            let _empty = resources::Resources::build(&empty, empty.resource_shape()).unwrap();
        })
        .count_total,
        0
    );
}
#[test]
fn default_fixed_and_growing_graphs_keep_logical_equality_and_debug() {
    let growing = GraphIr::builder()
        .node(NodeId::FIRST, IrNodeKind::Silence, ExecutionScope::Global)
        .build()
        .unwrap();
    let fixed = GraphIr::builder_with_storage(IrStorageShape {
        nodes: IrStorageEntries::new(7),
        ..IrStorageShape::default()
    })
    .unwrap()
    .node(NodeId::FIRST, IrNodeKind::Silence, ExecutionScope::Global)
    .build()
    .unwrap();
    assert_eq!(growing, fixed);
    assert_eq!(format!("{growing:?}"), format!("{fixed:?}"));
    compare(&fixed);
    assert_eq!(GraphIr::empty(), GraphIr::builder().build().unwrap());
}
#[test]
fn iterator_identity_accounting_preserves_u64_indices_and_span_counts_without_backing() {
    for ranges in [
        vec![],
        vec![HeldNoteCount::measured(0)],
        vec![HeldNoteCount::measured(3), HeldNoteCount::measured(5)],
        vec![HeldNoteCount::measured(u32::MAX); 3],
    ] {
        let indices = ranges
            .iter()
            .fold(0u64, |n, r| n.saturating_add(u64::from(r.get())));
        let expected = indices
            .saturating_mul(
                (size_of::<crate::identity::Slot>()
                    + size_of::<Option<crate::identity::LiveNote>>()) as u64,
            )
            .saturating_add(
                (ranges.len() as u64)
                    .saturating_mul(size_of::<crate::identity::Range>() as u64)
                    .saturating_mul(2),
            );
        assert_eq!(
            measure_allocations(|| assert_eq!(
                crate::render::identity_bytes(ranges.iter().copied()),
                expected
            ))
            .count_total,
            0
        );
    }
}
#[test]
fn forbidden_sampler_trigger_retains_semantic_error_and_matching_initial_advisory() {
    use crate::{
        diagnostics::{CompileError, CompileWarning},
        profile::{CostBudget, RenderLimits},
        quantities::CostRatio,
        report::{Fit, ResourceField},
    };
    let sample = PreparedSample::prepare(
        vec![0.25; 32],
        ChannelLayout::Mono,
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let zone = SampleZone::new(
        SampleRef::new(0),
        MidiNote::new(60).unwrap(),
        PlaybackRegion::new(SampleFrame::new(0), SampleFrame::new(32)).unwrap(),
    );
    let ir = GraphIr::builder()
        .sample(sample)
        .sample_map(SampleMap::first_match(vec![zone]))
        .node(NodeId::new(1), sampler(), ExecutionScope::Voice)
        .node(
            NodeId::new(2),
            IrNodeKind::Controller {
                kind: crate::controller::ControllerKind::ModWheel,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(1), parameters::SAMPLER_TRIGGER),
            ModulationDepth::new(ModulationUnit::Boolean, 1.0).unwrap(),
        )
        .build()
        .unwrap();
    let p = profile(ChannelLayout::Stereo);
    let l = p.limits();
    let l = RenderLimits::new(
        l.stream(),
        l.graph(),
        l.voices(),
        l.events(),
        l.observation(),
        l.mixing(),
        l.memory(),
        l.script(),
        l.recording(),
        CostBudget::new(CostRatio::limit(1e-9).unwrap()).unwrap(),
    )
    .unwrap();
    let outcome = compile(
        &ir,
        &RenderConfig::new(HostProfile::new(p.capabilities(), l).unwrap()),
    );
    assert!(
        matches!(outcome.plan(),Err(CompileError::SamplerSelection {node,message}) if *node==NodeId::new(1) && *message=="FirstMatch trigger cannot be modulated or driven by an authored parameter source")
    );
    assert!(outcome.report().arena_is_estimated());
    assert!(outcome.report().latency().paths().is_none());
    let row = outcome
        .report()
        .row(ResourceField::PredictedQuantumCostRatio)
        .unwrap();
    assert_eq!(row.fit(), Fit::Exceeds);
    assert!(outcome.warnings().iter().any(|warning|matches!(warning,CompileWarning::AdvisoryBudgetExceeded {field,predicted,permitted,contributor} if *field==row.field() && *predicted==row.requested() && *permitted==row.available() && *contributor==row.contributor())));
}

#[test]
fn complete_builder_refuses_every_workspace_and_analysis_reservation_without_partial_owners() {
    for after in 0..22 {
        let info = measure_allocations(|| {
            let builder = rich_builder(false, true, true);
            assert!(matches!(
                storage::faults::after(after, || builder.build()),
                Err(IrError::Storage(IrStorageError::Allocation(role))) if role==if after<WORKSPACE_ROLES.len(){WORKSPACE_ROLES[after]}else{ANALYSIS_ROLES[after-WORKSPACE_ROLES.len()]}
            ));
        });
        assert_eq!(info.bytes_current, 0, "fault rank {after}");
        assert_eq!(info.count_current, 0, "fault rank {after}");
    }
    let info = measure_allocations(|| {
        let builder = rich_builder(false, true, true);
        let graph = storage::faults::after(22, || builder.build()).unwrap();
        assert!(graph.resource_backing_bytes().unwrap().get() > 0);
    });
    assert_eq!(info.bytes_current, 0);
    assert_eq!(info.count_current, 0);
}
