use super::*;
use crate::{
    compile::post_lowering_tests,
    compile::storage::faults,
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
#[test]
fn routing_shape_is_counted_without_allocation() {
    let ir = rich(false, false);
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
    assert!(quote.is_some());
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
