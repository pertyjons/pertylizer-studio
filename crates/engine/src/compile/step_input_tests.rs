use super::*;
use crate::{
    compile::storage::{PreparationStage, PreparationStorageError, faults},
    ir::{ExecutionScope, NoteProducerDeclaration, SignalDomain},
    quantities::{Amplitude, Hertz, VoiceCount},
    tests::render_allocation::measure_allocations,
};
fn summed(voice: bool) -> GraphIr {
    let mut builder = GraphIr::builder();
    if voice {
        builder = builder
            .declaring(PlanDeclarations {
                note_producers: vec![NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(3),
                    simultaneous_holds: EventCount::NONE,
                }],
                held_notes: HeldNoteCount::measured(3),
                voices_per_instrument: VoiceCount::measured(3),
                ..PlanDeclarations::default()
            })
            .node(
                NodeId::new(1),
                IrNodeKind::Sine {
                    frequency: Hertz::new(317.0).unwrap(),
                    amplitude: Amplitude::UNITY,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Audio,
            );
    } else {
        for id in 1..=3 {
            builder = builder.node(
                NodeId::new(id),
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            );
        }
        builder = builder
            .node(NodeId::new(4), IrNodeKind::Mix, ExecutionScope::Global)
            .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global);
        for id in 1..=3 {
            builder = builder.connect(
                (NodeId::new(id), PortId::FIRST),
                (NodeId::new(4), PortId::FIRST),
                SignalDomain::Audio,
            );
        }
        builder = builder.connect(
            (NodeId::new(4), PortId::FIRST),
            (NodeId::new(5), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    builder.build().unwrap()
}
#[test]
fn every_compiler_input_rank_propagates_once_and_sticky_without_partial_plan_or_leak() {
    let config = RenderConfig::new(post_lowering_tests::profile());
    for (case, ir) in [
        (0, post_lowering_tests::fixture(2, false, false, false)),
        (1, summed(false)),
        (2, summed(true)),
    ] {
        let baseline = compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
            Some(crate::plan::PlanId::FILL)
        });
        let plan = baseline.plan().unwrap();
        match case {
            0 => {
                assert_eq!(plan.prepared_scripts().len(), 2);
                assert!(
                    baseline
                        .warnings()
                        .iter()
                        .any(|w| matches!(w, CompileWarning::ConversionInserted { .. }))
                );
            }
            1 | 2 => {
                let role = if case == 1 {
                    NodeRole::Global
                } else {
                    NodeRole::SharedSum
                };
                assert!(plan.ops().iter().any(|op|matches!(op,PlanOp::Node(step) if step.role()==role && step.kernel().is_same(node::accumulate_descriptor().kernel))));
            }
            _ => unreachable!(),
        }
        let expected = baseline
            .plan()
            .as_ref()
            .unwrap()
            .ops()
            .iter()
            .filter(|op| matches!(op, PlanOp::Node(_)))
            .count();
        assert!(expected > 1);
        for once in [false, true] {
            for rank in 0..=expected {
                let info = measure_allocations(|| {
                    let body = || {
                        compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(crate::plan::PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::Lowering, rank, body)
                    } else {
                        faults::after(PreparationStage::Lowering, rank, body)
                    };
                    if rank == expected {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert_eq!(
                            outcome.plan().unwrap_err(),
                            &CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::Lowering,
                                    role: "step input bindings"
                                }
                            )
                        );
                        assert!(outcome.report().arena_is_estimated());
                        assert!(!outcome.warnings().iter().any(|w| matches!(
                            w,
                            CompileWarning::ConversionInserted { .. }
                                | CompileWarning::InternalClearCostUnqualified { .. }
                        )));
                    }
                });
                assert_eq!(info.bytes_current, 0, "leak at {rank}, once {once}");
            }
        }
    }
}
