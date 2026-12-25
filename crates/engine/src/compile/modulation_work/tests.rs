use super::*;
use crate::{
    compile::{
        self, ArenaPolicy, CompileError, CompileWarning, PlanPreparation, RenderConfig,
        lookup_original, lowering_tables::tests as tables, post_lowering_tests, storage::faults,
    },
    ir::{
        ExecutionScope, IrNodeKind, LfoPolarity, LfoWaveform, ModulationDepth, ModulationUnit,
        NoteProducerDeclaration, PlanDeclarations, PortId, SignalDomain, StealingPolicy,
        parameters,
    },
    plan::{BufferSlot, PlanId},
    quantities::{
        Amplitude, EventCount, HeldNoteCount, Hertz, NormalizedValue, PhaseOffset, Seconds,
        VoiceCount,
    },
    tests::render_allocation::measure_allocations,
    time::{FrameCount, PlanPosition},
    tuning::PreparedTuning,
};
pub(crate) fn graph(voices: u32, steals: bool, bad: bool, reverse: bool) -> GraphIr {
    let mut b = GraphIr::builder()
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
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
    let lfo = IrNodeKind::Lfo {
        restart_on_assignment: false,
        rate: Hertz::new(2.0).unwrap(),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        waveform: LfoWaveform::Sine,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    };
    let mut nodes = vec![
        (9, lfo, ExecutionScope::Global),
        (8, lfo, ExecutionScope::Global),
        (7, lfo, ExecutionScope::Global),
        (10, lfo, ExecutionScope::Voice),
        (
            5,
            IrNodeKind::Sine {
                frequency: Hertz::new(317.0).unwrap(),
                amplitude: Amplitude::new(0.3).unwrap(),
            },
            ExecutionScope::Voice,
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
            ExecutionScope::Voice,
        ),
        (6, IrNodeKind::Amplifier, ExecutionScope::Voice),
        (3, IrNodeKind::Mix, ExecutionScope::Global),
        (2, IrNodeKind::Output, ExecutionScope::Global),
    ];
    let mut modulations = vec![(8, 7), (9, 7), (8, 10), (9, 10), (7, 5), (9, 5), (10, 5)];
    if reverse {
        nodes.reverse();
        modulations.reverse();
    }
    for (id, kind, scope) in nodes {
        b = b.node(NodeId::new(id), kind, scope);
    }
    for (a, z, port, domain) in [
        (5, 6, PortId::FIRST, SignalDomain::Audio),
        (11, 6, crate::node::AMPLIFIER_CONTROL, SignalDomain::Control),
        (6, 3, PortId::FIRST, SignalDomain::Audio),
        (3, 2, PortId::FIRST, SignalDomain::Audio),
    ] {
        b = b.connect(
            (NodeId::new(a), PortId::FIRST),
            (NodeId::new(z), port),
            domain,
        );
    }
    for (a, z) in modulations {
        b = b.modulate(
            (NodeId::new(a), PortId::FIRST),
            (
                NodeId::new(z),
                if z == 5 {
                    parameters::SINE_FREQUENCY
                } else {
                    parameters::LFO_RATE
                },
            ),
            ModulationDepth::new(
                ModulationUnit::Semitones,
                f32::from(u16::try_from(a).unwrap()) * 0.1,
            )
            .unwrap(),
        );
    }
    b.build().unwrap()
}
fn step(row: usize) -> ModulationStep {
    ModulationStep::new(BufferSlot::new(row), row, 0.25, true)
}
#[test]
fn quotes_cover_both_physical_capacities_and_selection_preserves_order_and_skipped_last() {
    for reverse in [false, true] {
        let ir = graph(3, true, false, reverse);
        let mut quote = None;
        assert_eq!(
            measure_allocations(
                || quote = Some(ModulationWorkStorageQuote::for_graph(&ir).unwrap())
            )
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let shape = ModulationWorkShape::for_graph(&ir).unwrap();
        assert_eq!(shape.landing.get(), 7);
        assert_eq!(shape.deferred.get(), 9);
        let mut held = None;
        let allocation = measure_allocations(|| held = Some(Work::new(&ir).unwrap()));
        let Work {
            mut deferred,
            mut landing,
        } = held.unwrap();
        let physical = STORAGE
            .add(
                STORAGE
                    .bytes::<PlanOp>(deferred.operations.capacity())
                    .unwrap(),
                STORAGE
                    .bytes::<&IrModulation>(landing.rows.capacity())
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(physical, quote.construction_backing_bound());
        assert_eq!(
            allocation.bytes_current,
            i64::try_from(physical.get()).unwrap()
        );
        assert_eq!(allocation.bytes_max, physical.get());
        assert_eq!(quote.retained_backing_bound(), PreparedBytes::NONE);
        let old: Vec<_> = ir
            .modulations()
            .iter()
            .filter(|m| m.target() == (NodeId::new(7), parameters::LFO_RATE))
            .collect();
        assert_eq!(
            measure_allocations(|| landing
                .select(NodeId::new(7), parameters::LFO_RATE)
                .unwrap())
            .count_total,
            0
        );
        assert_eq!(landing.rows(), old);
        assert_eq!(landing.rows().len(), 2);
        // Model a missing final source exactly as the old loop: its position still counts.
        let mut emitted = None;
        for (position, modulation) in landing.rows().iter().enumerate() {
            if modulation.id() == old[1].id() {
                continue;
            }
            emitted = Some(ModulationStep::new(
                BufferSlot::new(0),
                0,
                modulation.depth().amount(),
                position + 1 == landing.rows().len(),
            ));
        }
        assert!(!emitted.unwrap().last());
        assert_eq!(
            measure_allocations(|| {
                landing
                    .select(NodeId::new(2), parameters::LFO_RATE)
                    .unwrap();
                assert!(landing.rows().is_empty());
                landing
                    .select(NodeId::new(5), parameters::SINE_FREQUENCY)
                    .unwrap();
                assert_eq!(landing.rows().len(), 3);
                for row in 0..shape.deferred.get() {
                    deferred.push(step(row)).unwrap();
                }
            })
            .count_total,
            0
        );
        assert_eq!(deferred.len(), 9);
        assert_eq!(landing.rows.capacity(), 7);
        assert_eq!(deferred.operations.capacity(), 9);
    }
}
#[test]
fn inline_own_insertions_match_old_late_splice_without_allocating() {
    let ir = graph(3, true, false, false);
    let (v, p) = tables::analyzed(&ir);
    let mut state = Lowering::new(&ir, &v, &p).unwrap();
    for row in 0..3 {
        state
            .push_op(PlanOp::Output {
                source: BufferSlot::new(row),
            })
            .unwrap();
    }
    let mut old = state.ops.clone();
    let own: Vec<_> = (0..3).map(|row| PlanOp::Modulate(step(row))).collect();
    let at = old.len().saturating_sub(2);
    let mut cursor = OwnInsertions::new(state.ops.len(), 2);
    assert_eq!(
        measure_allocations(|| {
            for row in 0..3 {
                cursor.insert(&mut state, step(row)).unwrap();
            }
        })
        .count_total,
        0
    );
    for (offset, operation) in own.into_iter().enumerate() {
        old.insert(at.saturating_add(offset), operation);
    }
    assert_eq!(state.ops, old);
    assert_eq!(cursor.inserted, 3);
    assert_eq!(OwnInsertions::new(0, 4).at, 0);
}
#[test]
fn complete_lowering_matches_frozen_parent_with_own_and_deferred_voice_compositions() {
    let profile = post_lowering_tests::profile();
    for ir in [
        graph(3, true, false, false),
        graph(1, false, false, true),
        graph(1, true, false, false),
        graph(3, true, true, true),
        tables::global_monitor(),
        post_lowering_tests::fixture(2, false, false, true),
    ] {
        let (v, p) = tables::analyzed(&ir);
        let (mut warnings, mut old_warnings) = (vec![], vec![]);
        let mut run = |old: bool| {
            let lower = if old {
                lookup_original::lower_original
            } else {
                compile::lower
            };
            lower(
                &ir,
                &profile,
                &v,
                if old {
                    &mut old_warnings
                } else {
                    &mut warnings
                },
                ArenaPolicy::Reuse,
                &p,
                PlanPreparation {
                    id: PlanId::FILL,
                    sampler_maps: vec![],
                    sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
                },
            )
            .unwrap()
        };
        let new = run(false);
        let old = run(true);
        assert_eq!(new.fault, old.fault);
        assert_eq!(warnings, old_warnings);
        if ir.modulations().len() == 7 {
            let voices = usize::try_from(ir.voice_instances().get()).unwrap();
            assert_eq!(
                new.ops
                    .iter()
                    .filter(|op| matches!(op, PlanOp::Modulate(_)))
                    .count(),
                2 + 5 * voices
            );
            let quote = ModulationWorkShape::for_graph(&ir).unwrap();
            assert_eq!(quote.deferred.get(), 3 * voices);
            let source_steps = new
                .ops
                .iter()
                .take(new.prepass)
                .filter(|op| matches!(op, PlanOp::Modulate(_)))
                .count();
            assert_eq!(source_steps, 2 + 5 * voices);
            assert!(
                new.ops
                    .iter()
                    .skip(new.prepass)
                    .all(|op| !matches!(op, PlanOp::Modulate(_)))
            );
        }
        let render = new.fault.is_none();
        let new = new
            .into_plan(&profile, ir.declarations(), p.clone())
            .unwrap();
        let old = old.into_plan(&profile, ir.declarations(), p).unwrap();
        assert_eq!(new, old);
        if render {
            let a =
                crate::offline::render_offline(new, FrameCount::new(256), PlanPosition::ZERO, &[])
                    .unwrap();
            let b =
                crate::offline::render_offline(old, FrameCount::new(256), PlanPosition::ZERO, &[])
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
fn both_prefix_reservation_ranks_refuse_cleanly_in_factory_and_real_compiler() {
    for bad in [false, true] {
        let ir = graph(3, true, bad, false);
        let config = RenderConfig::new(post_lowering_tests::profile());
        let baseline =
            compile::compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || Some(PlanId::FILL));
        if bad {
            assert!(matches!(
                baseline.plan(),
                Err(CompileError::NodeNotPreparable { .. })
            ));
        } else {
            assert!(baseline.plan().is_ok());
        }
        for once in [false, true] {
            for rank in 0..=2 {
                let allocation = measure_allocations(|| {
                    let body = || Work::new(&ir);
                    let result = if once {
                        faults::once_after(PreparationStage::LoweringModulation, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringModulation, rank, body)
                    };
                    if rank == 2 {
                        assert!(result.is_ok());
                    } else {
                        assert!(
                            matches!(result, Err(PreparationStorageError::Allocation { stage: PreparationStage::LoweringModulation, role }) if role == ["deferred modulations", "modulation landing references"][rank])
                        );
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
                let allocation = measure_allocations(|| {
                    let body = || {
                        compile::compile_with_issuer(&ir, &config, ArenaPolicy::Reuse, || {
                            Some(PlanId::FILL)
                        })
                    };
                    let outcome = if once {
                        faults::once_after(PreparationStage::LoweringModulation, rank, body)
                    } else {
                        faults::after(PreparationStage::LoweringModulation, rank, body)
                    };
                    if rank == 2 {
                        assert_eq!(outcome, baseline);
                    } else {
                        assert!(outcome.report().arena_is_estimated());
                        assert!(matches!(
                            outcome.plan(),
                            Err(CompileError::PreparationStorage(
                                PreparationStorageError::Allocation {
                                    stage: PreparationStage::LoweringModulation,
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
fn zero_overflow_capacity_and_cursor_failure_are_explicit() {
    let zero = PreparationEntries::new(0);
    let one = PreparationEntries::new(1);
    let huge = PreparationEntries::new(usize::MAX);
    let empty = GraphIr::empty();
    let shape = ModulationWorkShape::new(zero, zero);
    let quote = ModulationWorkStorageQuote::for_shape(shape).unwrap();
    assert_eq!(quote.construction_backing_bound(), PreparedBytes::NONE);
    assert_eq!(
        measure_allocations(|| drop(faults::after(
            PreparationStage::LoweringModulation,
            0,
            || Work::new(&empty).unwrap()
        )))
        .count_total,
        0
    );
    for shape in [
        ModulationWorkShape::new(huge, zero),
        ModulationWorkShape::new(zero, huge),
    ] {
        assert!(matches!(
            ModulationWorkStorageQuote::for_shape(shape),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::LoweringModulation
            })
        ));
    }
    assert!(add(usize::MAX, 1).is_err());
    assert!(mul(usize::MAX, 2).is_err());
    let ir = graph(1, false, false, false);
    let Work {
        mut deferred,
        mut landing,
    } = Work::for_shape(ir.modulations(), ModulationWorkShape::new(one, zero)).unwrap();
    assert!(matches!(
        deferred.push(step(0)),
        Err(PreparationStorageError::Capacity {
            role: "deferred modulations",
            ..
        })
    ));
    assert!(matches!(
        landing.select(NodeId::new(7), parameters::LFO_RATE),
        Err(PreparationStorageError::Capacity {
            role: "modulation landing references",
            ..
        })
    ));
    landing
        .select(NodeId::new(2), parameters::LFO_RATE)
        .unwrap();
    assert!(landing.rows().is_empty());
    let (v, p) = tables::analyzed(&ir);
    let mut state = Lowering::new(&ir, &v, &p).unwrap();
    let mut cursor = OwnInsertions { at: 1, inserted: 0 };
    assert!(matches!(
        cursor.insert(&mut state, step(0)),
        Err(PreparationStorageError::Capacity {
            role: "schedule operation index",
            ..
        })
    ));
    assert_eq!(cursor.inserted, 0);
    for (at, inserted) in [(usize::MAX, 1), (0, usize::MAX)] {
        let mut cursor = OwnInsertions { at, inserted };
        assert!(matches!(
            cursor.insert(&mut state, step(0)),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::LoweringModulation
            })
        ));
        assert!(state.ops.is_empty());
        assert_eq!(cursor.inserted, inserted);
    }
}
