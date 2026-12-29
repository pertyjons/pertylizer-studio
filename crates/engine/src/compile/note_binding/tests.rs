use super::*;
use crate::{
    compile::post_lowering_tests,
    compile::storage::faults,
    ir::{ExecutionScope, SignalDomain},
    quantities::{Amplitude, Hertz, NormalizedValue, Seconds, VoiceCount},
    tests::render_allocation::measure_allocations,
    tuning::PreparedTuning,
};
fn graph(second: bool, distinct: bool, missing: bool) -> GraphIr {
    graph_with_fault(second, distinct, missing, false)
}
fn graph_with_fault(second: bool, distinct: bool, missing: bool, bad_envelope: bool) -> GraphIr {
    let mut b = GraphIr::builder().declaring(PlanDeclarations {
        note_producers: vec![crate::ir::NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(3),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(3),
        voices_per_instrument: VoiceCount::measured(3),
        ..PlanDeclarations::default()
    });
    for (base, scope) in [
        (10, ExecutionScope::Voice),
        (20, ExecutionScope::InstrumentInstance),
    ] {
        if base == 20 && !second {
            continue;
        }
        b = b
            .node(
                NodeId::new(base),
                IrNodeKind::Sine {
                    frequency: Hertz::new(317.0).unwrap(),
                    amplitude: Amplitude::UNITY,
                },
                scope,
            )
            .node(
                NodeId::new(base + 1),
                IrNodeKind::Envelope {
                    attack: if bad_envelope && base == 10 {
                        Seconds::new(1.0e10).unwrap()
                    } else {
                        Seconds::ZERO
                    },
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: crate::voice::EnvelopeShaping::LINEAR,
                },
                scope,
            )
            .node(NodeId::new(base + 2), IrNodeKind::Amplifier, scope)
            .connect(
                (NodeId::new(base), PortId::FIRST),
                (NodeId::new(base + 2), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(base + 1), PortId::FIRST),
                (NodeId::new(base + 2), crate::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (NodeId::new(base + 2), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Audio,
            );
        if !missing || base == 20 {
            let tuning = if distinct && base == 20 {
                PreparedTuning::prepare(&crate::tuning::TuningTable::equal_temperament_19())
                    .unwrap()
            } else {
                PreparedTuning::equal_temperament().unwrap()
            };
            b = b.tuning(scope, tuning);
        }
    }
    b.node(NodeId::new(2), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(1), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
#[test]
fn an_empty_binding_is_free_and_an_oversized_one_is_refused() {
    let zero = PreparationEntries::new(0);
    let quote =
        NoteBindingStorageQuote::for_shape(NoteBindingShape::new(zero, zero, zero, zero)).unwrap();
    assert_eq!(quote.construction_backing_bound(), PreparedBytes::NONE);
    for field in 0..4 {
        let mut counts = [zero; 4];
        counts[field] = PreparationEntries::new(usize::MAX);
        assert!(matches!(
            NoteBindingStorageQuote::for_shape(NoteBindingShape::new(
                counts[0], counts[1], counts[2], counts[3]
            )),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::NoteBinding
            })
        ));
    }
}
#[test]
fn every_binder_storage_refusal_cleans_up_and_real_compiler_preserves_typed_cause() {
    let ir = graph(true, true, false);
    for ir in [
        ir,
        graph(true, true, true),
        graph_with_fault(true, true, false, true),
    ] {
        let config = RenderConfig::new(post_lowering_tests::profile());
        let baseline = compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
            Some(crate::plan::PlanId::FILL)
        });
        if ir.nodes().iter().any(|node| matches!(node.kind(), IrNodeKind::Envelope {attack,..} if attack.as_f32() > 1.0e9)) {
            assert!(matches!(baseline.plan(), Err(CompileError::NodeNotPreparable {..})));
        } else if ir.tuning_of(ExecutionScope::Voice).is_some() {
            assert!(baseline.plan().is_ok());
        } else {
            assert!(matches!(
                baseline.plan(),
                Err(CompileError::ScopeWithoutTuning { .. })
            ));
        }
        assert!(
            baseline
                .warnings()
                .iter()
                .any(|warning| matches!(warning, CompileWarning::ConversionInserted { .. }))
        );
        for once in [false, true] {
            for rank in 0..=4 {
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(crate::plan::PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::NoteBinding, rank, body)
                    } else {
                        faults::after(PreparationStage::NoteBinding, rank, body)
                    };
                    if rank == 4 {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(!outcome.warnings().iter().any(|warning| matches!(
                            warning,
                            CompileWarning::ConversionInserted { .. }
                        )));
                        assert!(matches!(
                            outcome.plan(),
                            Err(CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::NoteBinding,
                                    ..
                                }
                            ))
                        ));
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
            }
        }
    }
}
