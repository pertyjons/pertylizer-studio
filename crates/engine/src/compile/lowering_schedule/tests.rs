use super::*;
use crate::{
    compile::storage::faults,
    compile::{lowering_tables::tests as tables, post_lowering_tests, routing::tests as routing},
    ir::{LfoPolarity, LfoWaveform, ModulationDepth, ModulationUnit, parameters},
    quantities::{Amplitude, Hertz, PhaseOffset},
    tests::render_allocation::measure_allocations,
};
pub(crate) fn feedback() -> GraphIr {
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
        compensation: crate::latency::CompensationPolicy::Decline,
        ..PlanDeclarations::default()
    });
    for (id, kind) in [
        (
            1,
            IrNodeKind::Constant {
                level: Amplitude::new(0.5).unwrap(),
            },
        ),
        (2, IrNodeKind::FeedbackDelay),
        (3, IrNodeKind::Mix),
        (4, IrNodeKind::Output),
    ] {
        b = b.node(NodeId::new(id), kind, ExecutionScope::Global);
    }
    for (a, z) in [(1, 3), (2, 3), (3, 2), (3, 4)] {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    b.build().unwrap()
}
fn modulation() -> GraphIr {
    let global = ExecutionScope::Global;
    let lfo = IrNodeKind::Lfo {
        restart_on_assignment: false,
        rate: Hertz::new(2.0).unwrap(),
        depth: crate::quantities::NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        waveform: LfoWaveform::Sine,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    };
    GraphIr::builder()
        .node(NodeId::new(8), lfo, global)
        .node(NodeId::new(7), lfo, global)
        .node(
            NodeId::new(5),
            IrNodeKind::Sine {
                frequency: Hertz::new(317.0).unwrap(),
                amplitude: Amplitude::new(0.3).unwrap(),
            },
            global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, global)
        .connect(
            (NodeId::new(5), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (NodeId::new(8), PortId::FIRST),
            (NodeId::new(7), parameters::LFO_RATE),
            ModulationDepth::new(ModulationUnit::Semitones, 2.0).unwrap(),
        )
        .modulate(
            (NodeId::new(7), PortId::FIRST),
            (NodeId::new(5), parameters::SINE_FREQUENCY),
            ModulationDepth::new(ModulationUnit::Semitones, 3.0).unwrap(),
        )
        .build()
        .unwrap()
}
fn arrays(state: &Lowering) -> PreparedBytes {
    STORAGE
        .add(
            STORAGE
                .add(
                    STORAGE.bytes::<PlanOp>(state.ops.capacity()).unwrap(),
                    STORAGE
                        .bytes::<PreparedNode>(state.prepared_nodes.capacity())
                        .unwrap(),
                )
                .unwrap(),
            STORAGE
                .bytes::<(NodeId, node::NodeTiming)>(state.node_timings.capacity())
                .unwrap(),
        )
        .unwrap()
}
fn inputs(ops: &[PlanOp]) -> PreparedBytes {
    let mut bytes = PreparedBytes::NONE;
    for op in ops {
        if let PlanOp::Node(step) = op {
            bytes = STORAGE
                .add(bytes, step.input_storage_bytes().unwrap())
                .unwrap();
        }
    }
    bytes
}
#[test]
fn graph_bounds_and_backing_cover_real_operations_and_separate_inputs() {
    for ir in [
        tables::graph(3, true, false, false),
        tables::graph(1, false, false, true),
        routing::rich(false, false),
        feedback(),
        modulation(),
        tables::global_monitor(),
        post_lowering_tests::fixture(2, true),
    ] {
        let (v, p) = tables::analyzed(&ir);
        let mut quote = None;
        assert_eq!(
            measure_allocations(
                || quote = Some(LoweringScheduleStorageQuote::for_graph(&ir, &v, &p).unwrap())
            )
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let shape = LoweringScheduleShape::for_graph(&ir, &v, &p).unwrap();
        let mut held = None;
        let allocation = measure_allocations(|| {
            let state = Lowering::for_shape(shape).unwrap();
            std::hint::black_box(&state.widths);
            held = Some(state);
        });
        let mut state = held.unwrap();
        assert_eq!(arrays(&state), quote.retained_backing_bound());
        let io = inputs(&state.ops);
        assert!(io <= quote.step_input_backing_bound());
        let all = STORAGE.add(arrays(&state), io).unwrap();
        let width = STORAGE.bytes::<usize>(state.widths.capacity()).unwrap();
        assert_eq!(
            allocation.bytes_current,
            i64::try_from(STORAGE.add(all, width).unwrap().get()).unwrap()
        );
        assert!(
            allocation.bytes_max
                <= STORAGE
                    .add(
                        quote.construction_backing_bound(),
                        quote.step_input_backing_bound()
                    )
                    .unwrap()
                    .get()
        );
        state.widths = Vec::new();
        assert_eq!(arrays(&state), quote.retained_backing_bound());
        if ir.voice_instances().get() == 3 {
            assert!(
                p.edges()
                    .iter()
                    .any(|row| row.compensation() != FrameCount::ZERO)
            );
        }
    }
}
#[test]
fn all_four_factory_ranks_and_real_compiler_refuse_without_retaining_owners() {
    let roles = [
        "schedule operations",
        "schedule prepared records",
        "schedule timing rows",
        "schedule buffer widths",
    ];
    for ir in [
        tables::graph(3, true, false, false),
        tables::graph(3, true, true, false),
    ] {
        let (v, p) = tables::analyzed(&ir);
        let config = RenderConfig::new(post_lowering_tests::profile());
        let baseline = compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
            Some(crate::plan::PlanId::FILL)
        });
        if ir
            .nodes()
            .iter()
            .any(|n| matches!(n.kind(),IrNodeKind::Envelope{attack,..}if attack.as_f32()>1.0e9))
        {
            assert!(matches!(
                baseline.plan(),
                Err(CompileError::NodeNotPreparable { .. })
            ));
        } else {
            assert!(baseline.plan().is_ok());
        }
        for once in [false, true] {
            for rank in 0..=4 {
                let allocation = measure_allocations(|| {
                    let body = || Lowering::new(&ir, &v, &p);
                    let result = if once {
                        faults::once_after(PreparationStage::LoweringSchedule, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringSchedule, rank, body)
                    };
                    if rank == 4 {
                        assert!(result.is_ok());
                    } else {
                        assert!(
                            matches!(result,Err(PreparationStorageError::Allocation{stage:PreparationStage::LoweringSchedule,role})if role==roles[rank])
                        );
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(crate::plan::PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::LoweringSchedule, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringSchedule, rank, body)
                    };
                    if rank == 4 {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(matches!(
                            outcome.plan(),
                            Err(CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::LoweringSchedule,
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
#[test]
fn capacity_guards_zero_overflow_and_latency_omissions_are_explicit() {
    let z = PreparationEntries::new(0);
    let one = PreparationEntries::new(1);
    let two = PreparationEntries::new(2);
    let shape = LoweringScheduleShape::new(z, z, z, z, z);
    let q = LoweringScheduleStorageQuote::for_shape(shape).unwrap();
    assert_eq!(q.construction_backing_bound(), PreparedBytes::NONE);
    assert_eq!(q.retained_backing_bound(), PreparedBytes::NONE);
    assert_eq!(q.step_input_backing_bound(), PreparedBytes::NONE);
    assert_eq!(
        measure_allocations(
            || drop(faults::after(PreparationStage::LoweringSchedule, 0, || {
                Lowering::for_shape(shape).unwrap()
            }))
        )
        .count_total,
        0
    );
    for field in 0..5 {
        let mut values = [z; 5];
        values[field] = PreparationEntries::new(usize::MAX);
        assert!(matches!(
            LoweringScheduleStorageQuote::for_shape(LoweringScheduleShape::new(
                values[0], values[1], values[2], values[3], values[4]
            )),
            Err(PreparationStorageError::Layout { .. })
        ));
    }
    assert!(add(usize::MAX, 1).is_err());
    assert!(mul(usize::MAX, 2).is_err());
    assert!(check_latency_order([EdgeId::new(2), EdgeId::new(1)].into_iter()).is_err());
    assert!(check_latency_order([EdgeId::new(1), EdgeId::new(1)].into_iter()).is_err());
    assert!(!latency_eligible(SignalDomain::Event, IrNodeKind::Silence));
    assert!(!latency_eligible(
        SignalDomain::Audio,
        IrNodeKind::FeedbackDelay
    ));
    let ir = feedback();
    let (v, p) = tables::analyzed(&ir);
    assert!(ir.edges().iter().any(|edge| {
        ir.node(edge.to().0)
            .is_some_and(|n| matches!(n.kind(), IrNodeKind::FeedbackDelay))
            && p.edges().iter().all(|path| path.edge() != edge.id())
    }));
    assert!(LoweringScheduleShape::for_graph(&ir, &v, &p).is_ok());
    assert!(matches!(
        LoweringScheduleShape::for_graph(&ir, &v, &crate::latency::PathLatencies::default()),
        Err(PreparationStorageError::Capacity { .. })
    ));
    let empty = GraphIr::builder().build().unwrap();
    assert!(matches!(
        LoweringScheduleShape::for_graph(&empty, &v, &p),
        Err(PreparationStorageError::Capacity { .. })
    ));
    let no_input = GraphIr::builder()
        .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .unwrap();
    let (no_conversions, _) = tables::analyzed(&no_input);
    assert!(matches!(
        LoweringScheduleShape::for_graph(&no_input, &no_conversions, &p),
        Err(PreparationStorageError::Capacity {
            role: "unknown schedule latency edge",
            ..
        })
    ));
    let mut state = Lowering::for_shape(LoweringScheduleShape::new(one, z, one, z, two)).unwrap();
    let copy = node::copy_descriptor();
    let prepared = state.prepare(node::prepare_copy()).unwrap();
    assert!(matches!(
        state.schedule(
            &copy,
            prepared,
            [None; MAX_INPUTS],
            ChannelLayout::Mono,
            NodeRole::Global
        ),
        Err(PreparationStorageError::Capacity {
            role: "schedule state records",
            ..
        })
    ));
    assert_eq!(state.states, 0);
    let op = || PlanOp::Output {
        source: BufferSlot::new(0),
    };
    assert!(matches!(
        state.insert_op(1, op()),
        Err(PreparationStorageError::Capacity {
            role: "schedule operation index",
            ..
        })
    ));
    state.push_op(op()).unwrap();
    state.insert_op(0, op()).unwrap();
    assert!(matches!(
        state.push_op(op()),
        Err(PreparationStorageError::Capacity {
            role: "schedule operations",
            ..
        })
    ));
    let mut state = Lowering::for_shape(LoweringScheduleShape::new(one, one, one, z, one)).unwrap();
    let prepared = state.prepare(node::prepare_copy()).unwrap();
    let result = faults::once_after(PreparationStage::Lowering, 0, || {
        state.schedule_into(
            &copy,
            prepared,
            [None; MAX_INPUTS],
            ChannelLayout::Mono,
            BufferSlot::new(0),
            NodeRole::Global,
        )
    });
    assert!(matches!(
        result,
        Err(PreparationStorageError::Allocation {
            stage: PreparationStage::Lowering,
            ..
        })
    ));
    assert_eq!(state.states, 0);
    assert!(state.ops.is_empty());
    let step = NodeStep::new(
        copy.kernel,
        NodeSlot::new(0),
        prepared,
        BufferSlot::new(0),
        ChannelLayout::Mono,
        [None; MAX_INPUTS],
        copy.in_place_safe,
    )
    .unwrap();
    assert!(matches!(
        state.insert_op(0, PlanOp::Node(step.clone())),
        Err(PreparationStorageError::Capacity {
            role: "direct schedule node",
            ..
        })
    ));
    assert!(matches!(
        state.push_op(PlanOp::Node(step)),
        Err(PreparationStorageError::Capacity {
            role: "direct schedule node",
            ..
        })
    ));
}
