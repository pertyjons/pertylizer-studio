use super::*;
use crate::{
    compile::post_lowering_tests,
    compile::storage::faults,
    ir::{ExecutionScope, SignalDomain, StealingPolicy},
    quantities::{Amplitude, Hertz, NormalizedValue, Seconds, VoiceCount},
    tests::render_allocation::measure_allocations,
    tuning::PreparedTuning,
};
pub(crate) fn graph(voices: u32, steals: bool, bad: bool, reverse: bool) -> GraphIr {
    let mut b = GraphIr::builder()
        .declaring(PlanDeclarations {
            compensation: crate::latency::CompensationPolicy::Compensate,
            note_producers: vec![crate::ir::NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(voices),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(voices),
            voices_per_instrument: VoiceCount::measured(voices),
            stealing: if steals {
                StealingPolicy::Oldest {
                    fade: FrameCount::new(8),
                }
            } else {
                StealingPolicy::None
            },
            ..PlanDeclarations::default()
        })
        .tuning(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
        );
    let voice = ExecutionScope::Voice;
    let global = ExecutionScope::Global;
    let mut nodes = vec![
        (
            10,
            IrNodeKind::Sine {
                frequency: Hertz::new(317.0).unwrap(),
                amplitude: Amplitude::new(0.4).unwrap(),
            },
            voice,
        ),
        (
            11,
            IrNodeKind::Envelope {
                attack: if bad {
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
            voice,
        ),
        (12, IrNodeKind::Amplifier, voice),
        (13, IrNodeKind::Monitor, voice),
        (
            15,
            IrNodeKind::Latency {
                frames: FrameCount::new(3),
            },
            voice,
        ),
        (
            16,
            IrNodeKind::Latency {
                frames: FrameCount::new(17),
            },
            voice,
        ),
        (
            17,
            IrNodeKind::Compressor {
                settings: crate::dynamics::CompressorSettings::new(
                    crate::quantities::Decibels::new(-20.0).unwrap(),
                    crate::quantities::Ratio::new(4.0).unwrap(),
                    crate::quantities::Milliseconds::new(10.0).unwrap(),
                    crate::quantities::Milliseconds::new(100.0).unwrap(),
                    crate::quantities::Decibels::ZERO,
                    NormalizedValue::FULL,
                    crate::dynamics::CompressorDetector::External {
                        cutoff: crate::quantities::CutoffFrequency::new(20.0).unwrap(),
                    },
                )
                .unwrap(),
            },
            voice,
        ),
        (2, IrNodeKind::Mix, global),
        (1, IrNodeKind::Output, global),
    ];
    let mut edges = vec![
        (10, 12, PortId::FIRST),
        (11, 12, crate::node::AMPLIFIER_CONTROL),
        (12, 13, PortId::FIRST),
        (13, 15, PortId::FIRST),
        (13, 16, PortId::FIRST),
        (15, 17, PortId::FIRST),
        (16, 17, PortId::new(1)),
        (17, 2, PortId::FIRST),
        (2, 1, PortId::FIRST),
    ];
    if reverse {
        nodes.reverse();
        edges.reverse();
    }
    for (id, kind, scope) in nodes {
        b = b.node(NodeId::new(id), kind, scope);
    }
    for (from, to, port) in edges {
        b = b.connect(
            (NodeId::new(from), PortId::FIRST),
            (NodeId::new(to), port),
            if from == 11 {
                SignalDomain::Control
            } else {
                SignalDomain::Audio
            },
        );
    }
    b.build().unwrap()
}
pub(crate) fn global_monitor() -> GraphIr {
    GraphIr::builder()
        .node(
            NodeId::new(90),
            IrNodeKind::Constant {
                level: Amplitude::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(91), IrNodeKind::Monitor, ExecutionScope::Global)
        .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(90), PortId::FIRST),
            (NodeId::new(91), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(91), PortId::FIRST),
            (NodeId::new(1), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap()
}
pub(crate) fn analyzed(ir: &GraphIr) -> (Validated, crate::latency::PathLatencies) {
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
#[test]
fn real_compiler_refusals_keep_stage_estimated_fallback_and_drop_all_owners() {
    for ir in [graph(3, true, false, false), graph(3, true, true, false)] {
        let config = RenderConfig::new(post_lowering_tests::profile());
        let baseline = compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
            Some(crate::plan::PlanId::FILL)
        });
        let bad = ir.nodes().iter().any(
            |node| matches!(node.kind(),IrNodeKind::Envelope{attack,..}if attack.as_f32()>1.0e9),
        );
        if bad {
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
            for rank in 0..=12 {
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(crate::plan::PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::LoweringTables, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringTables, rank, body)
                    };
                    if rank == 12 {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(matches!(
                            outcome.plan(),
                            Err(CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::LoweringTables,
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
fn zero_and_overflow_shapes_and_undersized_factories_fail_explicitly() {
    let z = PreparationEntries::new(0);
    let shape = LoweringTableShape::new(BindingTableShape::new(z, z, z, z, z), z, z, z, z, z);
    let quote = LoweringTableStorageQuote::for_shape(shape).unwrap();
    assert_eq!(quote.construction_backing_bound(), PreparedBytes::NONE);
    assert_eq!(quote.retained_backing_bound(), PreparedBytes::NONE);
    assert_eq!(
        measure_allocations(
            || drop(faults::after(PreparationStage::LoweringTables, 0, || {
                Initial::for_shape(shape).unwrap()
            }))
        )
        .count_total,
        0
    );
    for field in 0..10 {
        let mut n = [z; 10];
        n[field] = PreparationEntries::new(usize::MAX);
        let shape = LoweringTableShape::new(
            BindingTableShape::new(n[0], n[1], n[2], n[3], n[4]),
            n[5],
            n[6],
            n[7],
            n[8],
            n[9],
        );
        assert!(matches!(
            LoweringTableStorageQuote::for_shape(shape),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::LoweringTables
            })
        ));
    }
    assert!(matches!(
        add(usize::MAX, 1),
        Err(PreparationStorageError::Layout { .. })
    ));
    assert!(matches!(
        mul(usize::MAX, 2),
        Err(PreparationStorageError::Layout { .. })
    ));
}
