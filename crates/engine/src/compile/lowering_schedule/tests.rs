use super::*;
use crate::{
    compile::storage::faults,
    compile::{
        lookup_original, lowering_schedule_original, lowering_tables::tests as tables,
        post_lowering_tests, routing::tests as routing,
    },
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
fn parent(ir: &GraphIr) -> (Lowered, crate::latency::PathLatencies) {
    let (v, p) = tables::analyzed(ir);
    let out = lookup_original::lower_original(
        ir,
        &post_lowering_tests::profile(),
        &v,
        &mut vec![],
        ArenaPolicy::Reuse,
        &p,
        PlanPreparation {
            id: crate::plan::PlanId::FILL,
            sampler_maps: vec![],
            sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
        },
    )
    .unwrap();
    (out, p)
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
        post_lowering_tests::fixture(2, false, false, true),
    ] {
        let (v, p) = tables::analyzed(&ir);
        let (old, _) = parent(&ir);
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
        let actual_steps = old
            .ops
            .iter()
            .filter(|op| matches!(op, PlanOp::Node(_)))
            .count();
        assert!(actual_steps <= shape.steps.get());
        assert!(old.ops.len() <= shape.operations.get());
        assert!(old.prepared_nodes.len() <= shape.prepared.get());
        assert_eq!(old.node_timings.len(), shape.timings.get());
        let mut held = None;
        let allocation = measure_allocations(|| {
            let mut state = Lowering::for_shape(shape).unwrap();
            // Replay old semantic records only to measure the exact four capacities and
            // existing input-box representation; production API parity is separate.
            for op in &old.ops {
                STORAGE
                    .push(&mut state.ops, op.clone(), "schedule operations")
                    .unwrap();
            }
            for (index, row) in old.prepared_nodes.iter().enumerate() {
                assert_eq!(
                    state.prepare(*row).unwrap(),
                    crate::plan::PreparedSlot::new(index)
                );
            }
            for row in &old.node_timings {
                state.add_timing(*row).unwrap();
            }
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
        if ir.modulations().len() == 2 {
            assert_eq!(
                old.ops
                    .iter()
                    .filter(|op| matches!(op, PlanOp::Modulate(_)))
                    .count(),
                2
            );
        }
        if ir
            .nodes()
            .iter()
            .any(|n| matches!(n.kind(), IrNodeKind::FeedbackDelay))
        {
            assert!(
                old.ops
                    .iter()
                    .any(|op| matches!(op, PlanOp::FeedbackWrite { .. }))
            );
        }
        if ir.voice_instances().get() == 3 {
            assert!(old.prepared_nodes.len() < actual_steps);
            assert!(
                p.edges()
                    .iter()
                    .any(|row| row.compensation() != FrameCount::ZERO)
            );
            assert!(!old.sum_groups.is_empty());
        }
        if ir
            .nodes()
            .iter()
            .any(|n| matches!(n.kind(), IrNodeKind::Send { .. }))
        {
            assert!(old.ops.iter().any(|op| matches!(op,PlanOp::Node(step) if step.kernel().is_same(node::accumulate_descriptor().kernel))));
        }
    }
}
#[test]
fn scheduling_helpers_match_the_complete_frozen_parent_state() {
    let s = LoweringScheduleShape::new(
        PreparationEntries::new(4),
        PreparationEntries::new(4),
        PreparationEntries::new(3),
        PreparationEntries::new(1),
        PreparationEntries::new(8),
    );
    let mut new = Lowering::for_shape(s).unwrap();
    let mut old = lowering_schedule_original::Lowering {
        ops: vec![],
        prepared_nodes: vec![],
        node_timings: vec![],
        widths: vec![],
        inserted: 0,
        states: 0,
    };
    let copy = node::copy_descriptor();
    let prepared = node::prepare_copy();
    let a = new.prepare(prepared).unwrap();
    let b = old.prepare(prepared);
    assert_eq!(a, b);
    let first = new
        .schedule(
            &copy,
            a,
            [None; MAX_INPUTS],
            ChannelLayout::Mono,
            NodeRole::Global,
        )
        .unwrap();
    let old_first = old
        .schedule(
            &copy,
            b,
            [None; MAX_INPUTS],
            ChannelLayout::Mono,
            NodeRole::Global,
        )
        .unwrap();
    assert_eq!(first, old_first);
    let a = new.prepare(prepared).unwrap();
    let b = old.prepare(prepared);
    let bindings = node::kernels::pair_inputs(Some(first.1), None);
    assert_eq!(
        new.schedule_into(
            &copy,
            a,
            bindings,
            ChannelLayout::Mono,
            first.1,
            NodeRole::SharedSum
        )
        .unwrap(),
        old.schedule_into(
            &copy,
            b,
            bindings,
            ChannelLayout::Mono,
            first.1,
            NodeRole::SharedSum
        )
        .unwrap()
    );
    let (mut warnings, mut old_warnings) = (vec![], vec![]);
    let conversion = crate::validate::Conversion::MonoToStereo;
    let out = new
        .widen(
            first.1,
            ChannelLayout::Stereo,
            EdgeId::new(7),
            conversion,
            NodeRole::Global,
            &mut warnings,
        )
        .unwrap();
    let old_out = old
        .widen(
            first.1,
            ChannelLayout::Stereo,
            EdgeId::new(7),
            conversion,
            NodeRole::Global,
            &mut old_warnings,
        )
        .unwrap();
    assert_eq!(out, old_out);
    let row = (
        NodeId::new(9),
        node::timing_of(
            IrNodeKind::Silence,
            post_lowering_tests::profile().capabilities().sample_rate(),
        ),
    );
    new.add_timing(row).unwrap();
    old.node_timings.push(row);
    let op = PlanOp::Output { source: out };
    new.push_op(op.clone()).unwrap();
    old.ops.push(op);
    let op = PlanOp::Modulate(crate::plan::ModulationStep::new(first.1, 0, 0.25, true));
    new.insert_op(0, op.clone()).unwrap();
    old.ops.insert(0, op);
    assert_eq!(new.ops, old.ops);
    assert_eq!(new.prepared_nodes, old.prepared_nodes);
    assert_eq!(new.node_timings, old.node_timings);
    assert_eq!(new.widths, old.widths);
    assert_eq!(new.inserted, old.inserted);
    assert_eq!(new.states, old.states);
    assert_eq!(warnings, old_warnings);
}
#[test]
fn full_lowering_faults_warnings_and_finite_positive_audio_match_parent() {
    let profile = post_lowering_tests::profile();
    for ir in [
        tables::graph(3, true, false, false),
        tables::graph(1, true, false, true),
        tables::graph(3, true, true, false),
        routing::rich(true, false),
        feedback(),
        modulation(),
        tables::global_monitor(),
        post_lowering_tests::fixture(2, false, false, true),
    ] {
        let (v, p) = tables::analyzed(&ir);
        let (mut warnings, mut old_warnings) = (vec![], vec![]);
        let new = lower(
            &ir,
            &profile,
            &v,
            &mut warnings,
            ArenaPolicy::Reuse,
            &p,
            PlanPreparation {
                id: crate::plan::PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
            },
        )
        .unwrap();
        let old = lookup_original::lower_original(
            &ir,
            &profile,
            &v,
            &mut old_warnings,
            ArenaPolicy::Reuse,
            &p,
            PlanPreparation {
                id: crate::plan::PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
            },
        )
        .unwrap();
        assert_eq!(new.fault, old.fault);
        assert_eq!(warnings, old_warnings);
        assert_eq!(new.inserted, old.inserted);
        let render = new.fault.is_none();
        let new = new
            .into_plan(&profile, ir.declarations(), p.clone())
            .unwrap();
        let old = old.into_plan(&profile, ir.declarations(), p).unwrap();
        assert_eq!(new, old);
        if render {
            let a = crate::offline::render_offline(
                new,
                FrameCount::new(256),
                crate::time::PlanPosition::ZERO,
                &[],
            )
            .unwrap();
            let b = crate::offline::render_offline(
                old,
                FrameCount::new(256),
                crate::time::PlanPosition::ZERO,
                &[],
            )
            .unwrap();
            assert!(a.iter().all(|s| s.is_finite()));
            assert!(b.iter().all(|s| s.is_finite()));
            assert_eq!(
                a.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
            );
            if ir.nodes().iter().any(|n| n.id() == NodeId::new(90)) {
                assert!(a.iter().any(|s| *s != 0.0));
            }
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
