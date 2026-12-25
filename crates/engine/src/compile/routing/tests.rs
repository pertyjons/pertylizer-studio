use super::*;
use crate::{
    compile::storage::faults,
    compile::{lookup_original, post_lowering_tests, routing_original},
    controller::BipolarValue,
    ir::SignalDomain,
    quantities::{Amplitude, NormalizedValue, Seconds},
    tests::render_allocation::measure_allocations,
};
fn strip() -> IrNodeKind {
    IrNodeKind::Channel {
        fader: Amplitude::UNITY,
        pan: BipolarValue::ZERO,
        muted: false,
    }
}
fn send(post: bool) -> IrNodeKind {
    if post {
        IrNodeKind::PostFaderSend {
            fader: Amplitude::UNITY,
            pan: BipolarValue::ZERO,
            muted: false,
            level: Amplitude::UNITY,
        }
    } else {
        IrNodeKind::Send {
            level: Amplitude::UNITY,
            muted: false,
        }
    }
}
pub(crate) fn rich(reverse: bool, bad: bool) -> GraphIr {
    let ch = ExecutionScope::Channel(ChannelTag::FIRST);
    let a = ExecutionScope::Bus(BusTag::FIRST);
    let b = ExecutionScope::Bus(BusTag::new(1));
    let mut nodes = vec![
        (
            90,
            IrNodeKind::Constant {
                level: Amplitude::new(0.7).unwrap(),
            },
            ExecutionScope::Global,
        ),
        (70, strip(), ch),
        (60, send(false), ch),
        (50, send(true), ch),
        (40, IrNodeKind::Mix, a),
        (30, strip(), a),
        (20, send(false), a),
        (45, IrNodeKind::Mix, b),
        (35, strip(), b),
        (2, IrNodeKind::Mix, ExecutionScope::Global),
        (1, IrNodeKind::Output, ExecutionScope::Global),
    ];
    let mut edges = vec![
        (90, 70),
        (90, 60),
        (90, 50),
        (60, 40),
        (50, 45),
        (40, 30),
        (30, 20),
        (20, 45),
        (45, 35),
        (70, 2),
        (30, 2),
        (35, 2),
        (2, 1),
    ];
    if bad {
        nodes.push((
            99,
            IrNodeKind::Envelope {
                attack: Seconds::new(1.0e10).unwrap(),
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Global,
        ));
    }
    if reverse {
        nodes.reverse();
        edges.reverse();
    }
    let mut builder = GraphIr::builder();
    for (id, kind, scope) in nodes {
        builder = builder.node(NodeId::new(id), kind, scope);
    }
    for (from, to) in edges {
        builder = builder.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    builder.build().unwrap()
}
fn analyzed(ir: &GraphIr) -> (Validated, crate::latency::PathLatencies) {
    let p = post_lowering_tests::profile();
    let validated = validate(ir, p.capabilities().channel_layout()).unwrap();
    let paths = crate::latency::analyze(
        ir,
        validated.order(),
        p.capabilities().sample_rate(),
        ir.declarations().compensation,
    )
    .unwrap();
    (validated, paths)
}
fn old_lower(ir: &GraphIr) -> (Lowered, crate::latency::PathLatencies) {
    let (validated, paths) = analyzed(ir);
    let p = post_lowering_tests::profile();
    let lowered = lookup_original::lower_original(
        ir,
        &p,
        &validated,
        &mut vec![],
        ArenaPolicy::Reuse,
        &paths,
        PlanPreparation {
            id: PlanId::FILL,
            sampler_maps: vec![],
            sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
        },
    )
    .unwrap();
    (lowered, paths)
}
struct Rows {
    channels: Vec<ChannelRecord>,
    strips: Vec<BusStrip>,
    sends: Vec<SendNode>,
}
fn rows(ir: &GraphIr) -> Rows {
    let (lowered, paths) = old_lower(ir);
    let plan = lowered
        .into_plan(&post_lowering_tests::profile(), ir.declarations(), paths)
        .unwrap();
    Rows {
        channels: plan.channels().to_vec(),
        strips: plan
            .buses()
            .iter()
            .map(|r| (r.strip, r.tag, [r.fader, r.pan, r.mute]))
            .collect(),
        sends: plan
            .sends()
            .iter()
            .map(|r| {
                (
                    r.node,
                    ir.scope_of(r.node).unwrap(),
                    matches!(
                        ir.node(r.node).unwrap().kind(),
                        IrNodeKind::PostFaderSend { .. }
                    ),
                    r.level,
                    r.mute,
                )
            })
            .collect(),
    }
}
fn fill(shape: RoutingShape, rows: &Rows) -> Result<Pending, PreparationStorageError> {
    let mut p = Pending::for_shape(shape)?;
    for r in &rows.channels {
        p.push_channel(*r)?;
    }
    for r in &rows.strips {
        p.push_bus_strip(*r)?;
    }
    for r in &rows.sends {
        p.push_send(*r)?;
    }
    Ok(p)
}
fn retained(output: &Output) -> PreparedBytes {
    STORAGE
        .add(
            STORAGE
                .add(
                    STORAGE
                        .bytes::<ChannelRecord>(output.channels.capacity())
                        .unwrap(),
                    STORAGE.bytes::<BusRecord>(output.buses.capacity()).unwrap(),
                )
                .unwrap(),
            STORAGE
                .bytes::<SendRecord>(output.sends.capacity())
                .unwrap(),
        )
        .unwrap()
}
#[test]
fn whole_lowering_records_faults_warnings_and_finite_audio_match_parent() {
    let p = post_lowering_tests::profile();
    for ir in [
        rich(false, false),
        rich(true, false),
        rich(false, true),
        post_lowering_tests::fixture(0, false, false, false),
    ] {
        let (validated, paths) = analyzed(&ir);
        let mut warnings = vec![];
        let mut old_warnings = vec![];
        let new = lower(
            &ir,
            &p,
            &validated,
            &mut warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
            },
        )
        .unwrap();
        let old = lookup_original::lower_original(
            &ir,
            &p,
            &validated,
            &mut old_warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
            },
        )
        .unwrap();
        assert_eq!(new.fault, old.fault);
        assert_eq!(warnings, old_warnings);
        assert_eq!(new.inserted, old.inserted);
        let can_render = new.fault.is_none();
        let new = new.into_plan(&p, ir.declarations(), paths.clone()).unwrap();
        let old = old.into_plan(&p, ir.declarations(), paths).unwrap();
        assert_eq!(new, old);
        if !new.channels().is_empty() {
            assert_eq!(new.channels().len(), 1);
            assert_eq!(new.buses().len(), 2);
            assert_eq!(new.sends().len(), 3);
        }
        if can_render {
            let new = crate::offline::render_offline(
                new,
                FrameCount::new(256),
                crate::time::PlanPosition::ZERO,
                &[],
            )
            .unwrap();
            let old = crate::offline::render_offline(
                old,
                FrameCount::new(256),
                crate::time::PlanPosition::ZERO,
                &[],
            )
            .unwrap();
            assert_eq!(
                new.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                old.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
            );
            if ir
                .nodes()
                .iter()
                .any(|n| matches!(n.kind(), IrNodeKind::Send { .. }))
            {
                assert!(new.iter().any(|x| *x != 0.0));
            }
        }
    }
}
#[test]
fn construction_quote_actual_retention_and_all_refusal_roles_agree() {
    let ir = rich(false, false);
    let rows = rows(&ir);
    let shape = RoutingShape::for_graph(&ir);
    assert_eq!(
        (
            shape.channels.get(),
            shape.buses.get(),
            shape.sends.get(),
            shape.entries.get()
        ),
        (1, 2, 3, 2)
    );
    let mut quote = None;
    assert_eq!(
        measure_allocations(|| quote = Some(RoutingStorageQuote::for_graph(&ir).unwrap()))
            .count_total,
        0
    );
    let quote = quote.unwrap();
    let mut output = None;
    let allocation = measure_allocations(|| {
        output = Some(
            fill(shape, &rows)
                .unwrap()
                .finish(&ir, PlanId::FILL)
                .unwrap(),
        )
    });
    let output = output.unwrap();
    assert!(output.fault.is_none());
    assert_eq!(
        allocation.bytes_current,
        i64::try_from(retained(&output).get()).unwrap()
    );
    assert_eq!(retained(&output), quote.retained_backing_bound());
    assert!(allocation.bytes_max <= quote.construction_backing_bound().get());
    let roles = [
        "routing channel records",
        "routing bus strips",
        "routing send nodes",
        "routing bus entry index",
        "routing bus records",
        "routing channel tag index",
        "routing bus tag index",
        "routing send records",
    ];
    for once in [false, true] {
        for rank in 0..=roles.len() {
            let allocation = measure_allocations(|| {
                let body = || fill(shape, &rows).and_then(|p| p.finish(&ir, PlanId::FILL));
                let result = if once {
                    faults::once_after(PreparationStage::Routing, rank, body)
                } else {
                    faults::after(PreparationStage::Routing, rank, body)
                };
                if rank == roles.len() {
                    assert!(result.unwrap().fault.is_none());
                } else {
                    assert!(
                        matches!(result,Err(PreparationStorageError::Allocation {stage:PreparationStage::Routing,role})if role==roles[rank])
                    );
                }
            });
            assert_eq!(allocation.bytes_current, 0);
        }
    }
}
fn direct_graph(first_good: bool) -> GraphIr {
    let mut b = GraphIr::builder();
    for (id, kind, scope) in [
        (3, IrNodeKind::Mix, ExecutionScope::Bus(BusTag::FIRST)),
        (20, IrNodeKind::Mix, ExecutionScope::Bus(BusTag::FIRST)),
        (4, IrNodeKind::Mix, ExecutionScope::Bus(BusTag::new(1))),
        (
            33,
            IrNodeKind::Silence,
            ExecutionScope::Bus(BusTag::new(33)),
        ),
        (50, send(true), ExecutionScope::Channel(ChannelTag::FIRST)),
        (51, send(false), ExecutionScope::Bus(BusTag::FIRST)),
        (52, send(false), ExecutionScope::Global),
        (99, IrNodeKind::Silence, ExecutionScope::Global),
    ] {
        b = b.node(NodeId::new(id), kind, scope);
    }
    let mut targets = vec![(50, 99), (50, 20), (51, 20), (52, 33)];
    if first_good {
        targets.swap(0, 1);
    }
    for (from, to) in targets {
        b = b.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    b.build().unwrap()
}
fn direct_rows(missing_entry: bool, unknown_scope: bool) -> Rows {
    let slot = |at| ParameterSlot::new(PlanId::FILL, at);
    let channel = |node| ChannelRecord {
        id: ChannelId::new(PlanId::FILL, 99),
        tag: ChannelTag::FIRST,
        node: NodeId::new(node),
        fader: slot(0),
        pan: slot(1),
        mute: slot(2),
    };
    let mut strips = vec![
        (NodeId::new(7), BusTag::FIRST, [slot(3), slot(4), slot(5)]),
        (NodeId::new(3), BusTag::FIRST, [slot(6), slot(7), slot(8)]),
    ];
    if missing_entry {
        strips.push((
            NodeId::new(1),
            BusTag::new(9),
            [slot(9), slot(10), slot(11)],
        ));
    }
    Rows {
        channels: vec![channel(60), channel(40)],
        strips,
        sends: vec![
            (
                NodeId::new(52),
                if unknown_scope {
                    ExecutionScope::Global
                } else {
                    ExecutionScope::Channel(ChannelTag::new(99))
                },
                false,
                slot(12),
                slot(13),
            ),
            (
                NodeId::new(51),
                ExecutionScope::Bus(BusTag::FIRST),
                false,
                slot(14),
                slot(15),
            ),
            (
                NodeId::new(50),
                ExecutionScope::Channel(ChannelTag::FIRST),
                true,
                slot(16),
                slot(17),
            ),
        ],
    }
}
#[test]
fn parent_finalizer_keeps_last_duplicates_id_gaps_first_cable_and_faults() {
    for first_good in [false, true] {
        for missing_entry in [false, true] {
            for unknown_scope in [false, true] {
                let ir = direct_graph(first_good);
                let rows = direct_rows(missing_entry, unknown_scope);
                let shape = RoutingShape::new(
                    PreparationEntries::new(rows.channels.len()),
                    PreparationEntries::new(rows.strips.len()),
                    PreparationEntries::new(rows.sends.len()),
                    RoutingShape::for_graph(&ir).entries,
                );
                for prior in [
                    None,
                    Some(CompileError::DestinationWithoutSlot {
                        node: NodeId::new(9000),
                    }),
                ] {
                    let old = routing_original::Pending {
                        channels: rows.channels.clone(),
                        bus_strips: rows.strips.clone(),
                        send_nodes: rows.sends.clone(),
                    }
                    .finish(&ir, PlanId::FILL, prior);
                    let new = fill(shape, &rows)
                        .unwrap()
                        .finish(&ir, PlanId::FILL)
                        .unwrap();
                    assert_eq!(
                        retained(&new),
                        RoutingStorageQuote::for_shape(shape)
                            .unwrap()
                            .retained_backing_bound()
                    );
                    assert_eq!(new.buses.capacity(), rows.strips.len());
                    assert_eq!(new.sends.capacity(), rows.sends.len());
                    assert_eq!(new.channels, old.0);
                    assert_eq!(new.buses, old.1);
                    assert_eq!(new.sends, old.2);
                    assert_eq!(prior.or(new.fault), old.3);
                    assert_eq!(new.buses[0].id.index(), usize::from(missing_entry));
                    let from_bus = new
                        .sends
                        .iter()
                        .find(|r| r.node == NodeId::new(51))
                        .unwrap();
                    assert!(
                        matches!(from_bus.from,crate::plan::SendSource::Bus(id)if id==new.buses[1].id)
                    );
                    assert_eq!(from_bus.tap, crate::plan::SendTap::PostFader);
                    assert_eq!(
                        new.sends.iter().any(|r| r.node == NodeId::new(50)),
                        first_good
                    );
                    if first_good {
                        let record = new
                            .sends
                            .iter()
                            .find(|r| r.node == NodeId::new(50))
                            .unwrap();
                        assert!(
                            matches!(record.from,crate::plan::SendSource::Channel(id)if id==new.channels[1].id)
                        );
                    }
                    let expected = if missing_entry {
                        1
                    } else if !first_good {
                        50
                    } else {
                        52
                    };
                    assert!(
                        matches!(new.fault,Some(CompileError::DestinationWithoutSlot{node})if node==NodeId::new(expected))
                    );
                }
            }
        }
    }
}
#[test]
fn index_queries_zero_overflow_and_capacity_causes_are_explicit() {
    let values = [
        (BusTag::new(2), NodeId::new(8)),
        (BusTag::FIRST, NodeId::new(3)),
        (BusTag::new(2), NodeId::new(4)),
    ];
    let old: HashMap<_, _> = values.into_iter().collect();
    let index = LastIndex::new(values.len(), values.into_iter(), "test routing index").unwrap();
    assert_eq!(
        measure_allocations(|| {
            for (key, value) in &old {
                assert_eq!(index.get(key), Some(value));
            }
            assert_eq!(index.get(&BusTag::new(99)), None);
        })
        .count_total,
        0
    );
    for n in [2, 4] {
        assert!(matches!(
            LastIndex::new(n, values.into_iter(), "test routing index"),
            Err(PreparationStorageError::Capacity {
                stage: PreparationStage::Routing,
                role: "test routing index"
            })
        ));
    }
    let zero = PreparationEntries::new(0);
    let shape = RoutingShape::new(zero, zero, zero, zero);
    let quote = RoutingStorageQuote::for_shape(shape).unwrap();
    assert_eq!(quote.construction_backing_bound(), PreparedBytes::NONE);
    assert_eq!(quote.retained_backing_bound(), PreparedBytes::NONE);
    let ir = GraphIr::builder().build().unwrap();
    let allocation = measure_allocations(|| {
        let output = faults::after(PreparationStage::Routing, 0, || {
            Pending::new(&ir)
                .unwrap()
                .finish(&ir, PlanId::FILL)
                .unwrap()
        });
        assert!(
            output.channels.is_empty()
                && output.buses.is_empty()
                && output.sends.is_empty()
                && output.fault.is_none()
        );
    });
    assert_eq!(allocation.count_total, 0);
    assert_eq!(allocation.bytes_current, 0);
    for field in 0..4 {
        let mut counts = [zero; 4];
        counts[field] = PreparationEntries::new(usize::MAX);
        assert!(matches!(
            RoutingStorageQuote::for_shape(RoutingShape::new(
                counts[0], counts[1], counts[2], counts[3]
            )),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::Routing
            })
        ));
    }
}
#[test]
fn real_compiler_all_storage_ranks_preserve_cause_and_cleanup_phase() {
    for ir in [rich(false, false), rich(false, true)] {
        let config = RenderConfig::new(post_lowering_tests::profile());
        let baseline = compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || Some(PlanId::FILL));
        if ir
            .nodes()
            .iter()
            .any(|n| matches!(n.kind(), IrNodeKind::Envelope { .. }))
        {
            assert!(matches!(
                baseline.plan(),
                Err(CompileError::NodeNotPreparable { .. })
            ));
        } else {
            assert!(baseline.plan().is_ok());
        }
        assert!(
            baseline
                .warnings()
                .iter()
                .any(|w| matches!(w, CompileWarning::ConversionInserted { .. }))
        );
        for once in [false, true] {
            for rank in 0..=8 {
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || Some(PlanId::FILL))
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::Routing, rank, body)
                    } else {
                        faults::after(PreparationStage::Routing, rank, body)
                    };
                    if rank == 8 {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(matches!(
                            outcome.plan(),
                            Err(CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::Routing,
                                    ..
                                }
                            ))
                        ));
                        assert!(
                            !outcome
                                .warnings()
                                .iter()
                                .any(|w| matches!(w, CompileWarning::ConversionInserted { .. }))
                        );
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
            }
        }
    }
}
