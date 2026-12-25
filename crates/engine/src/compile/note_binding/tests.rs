use super::*;
use crate::{
    compile::storage::faults,
    compile::{lookup_original, note_binding_original, post_lowering_tests},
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
fn old_plan(ir: &GraphIr) -> CompiledPlan {
    let (validated, paths) = analyzed(ir);
    let p = post_lowering_tests::profile();
    lookup_original::lower_original(
        ir,
        &p,
        &validated,
        &mut vec![],
        ArenaPolicy::Reuse,
        &paths,
        PlanPreparation {
            id: crate::plan::PlanId::FILL,
            sampler_maps: vec![],
            sampler_preparation: &mut crate::sample::preparation::NativeSamplerPreparation,
        },
    )
    .unwrap()
    .into_plan(&p, ir.declarations(), paths)
    .unwrap()
}
fn tables(ir: &GraphIr, plan: &CompiledPlan) -> lookup::PrimaryLookups {
    let (validated, paths) = analyzed(ir);
    let mut tables = lookup::PrimaryLookups::new(ir, &validated, &paths).unwrap();
    for (id, _, slot) in plan.authored_steps() {
        let _ = tables.node_slots.insert(*id, *slot).unwrap();
        let _ = tables
            .prepared_slots
            .insert(*id, plan.prepared_slot_for_node(*slot).unwrap())
            .unwrap();
    }
    tables
}
#[test]
fn complete_parent_binder_matches_success_faults_partial_records_and_ranges() {
    for ir in [
        graph(false, false, false),
        graph(true, false, false),
        graph(true, true, false),
        graph(true, true, true),
    ] {
        let plan = old_plan(&ir);
        let tables = tables(&ir, &plan);
        for case in 0..7 {
            let mut parameters = plan.parameter_targets().to_vec();
            let mut addresses = plan.note_addresses().to_vec();
            let altered = tables_for_case(&ir, &plan, case);
            match case {
                1 => addresses.push(addresses[0]),
                2 => parameters.clear(),
                4 => {
                    addresses
                        .iter_mut()
                        .find(|address| address.node == NodeId::new(11))
                        .unwrap()
                        .node = NodeId::new(10);
                }
                5 => addresses.push(NoteAddress {
                    node: NodeId::new(9999),
                    slot: NoteSlot::new(plan.id(), 999),
                }),
                6 => parameters.extend(parameters.clone()),
                _ => {}
            }
            // A missing prepared record is exercised with a fresh table whose
            // oscillator key is never populated, not with an arbitrary slot.
            let slots = if case == 3 || case == 4 {
                &altered
            } else {
                &tables
            };
            let mut targets = plan.note_targets().to_vec();
            for target in &mut targets {
                target.magnitudes = crate::plan::NoteMagnitudeRange::EMPTY;
            }
            let mut old_targets = targets.clone();
            let mut old_magnitudes = vec![];
            let mut old_tunings = vec![];
            let old_fault = note_binding_original::Inputs {
                ir: &ir,
                plan_id: plan.id(),
                node_slots: &slots.node_slots,
                prepared_slots: &slots.prepared_slots,
                parameter_targets: &parameters,
                note_addresses: &addresses,
            }
            .run(&mut old_targets, &mut old_magnitudes, &mut old_tunings)
            .err();
            let new = Inputs {
                ir: &ir,
                plan_id: plan.id(),
                node_slots: &slots.node_slots,
                prepared_slots: &slots.prepared_slots,
                parameter_targets: &parameters,
                note_addresses: &addresses,
            }
            .bind(&mut targets)
            .unwrap();
            assert_eq!(new.fault, old_fault, "case {case}");
            assert_eq!(targets, old_targets);
            assert_eq!(new.note_magnitudes, old_magnitudes);
            assert_eq!(new.prepared_tunings, old_tunings);
            if ir.tuning_of(ExecutionScope::Voice).is_some() {
                if case == 3 {
                    assert!(matches!(
                        new.fault,
                        Some(CompileError::MagnitudeWithoutPreparedRecord { .. })
                    ));
                }
                if case == 4 {
                    assert!(matches!(
                        new.fault,
                        Some(CompileError::NoteScopeWithoutVelocity { .. })
                    ));
                }
            }

            if !ir.tunings().is_empty() && case == 1 {
                assert!(matches!(
                    new.fault,
                    Some(CompileError::AmbiguousNoteScope { .. })
                ));
            }
            if case == 2 {
                assert!(matches!(
                    new.fault,
                    Some(CompileError::DestinationWithoutSlot { .. })
                        | Some(CompileError::ScopeWithoutTuning { .. })
                ));
            }
        }
    }
}
fn tables_for_case(ir: &GraphIr, plan: &CompiledPlan, case: usize) -> lookup::PrimaryLookups {
    let (validated, paths) = analyzed(ir);
    let mut t = lookup::PrimaryLookups::new(ir, &validated, &paths).unwrap();
    for (id, _, slot) in plan.authored_steps() {
        if case != 4 || *id != NodeId::new(11) {
            let _ = t.node_slots.insert(*id, *slot).unwrap();
        }
        if case != 3 || *id != NodeId::new(10) {
            let _ = t
                .prepared_slots
                .insert(*id, plan.prepared_slot_for_node(*slot).unwrap())
                .unwrap();
        }
    }
    t
}
#[test]
fn parameter_index_keeps_last_duplicate_and_quote_covers_actual_capacities() {
    for distinct in [false, true] {
        let ir = graph(true, distinct, false);
        let plan = old_plan(&ir);
        let tables = tables(&ir, &plan);
        let mut parameters = plan.parameter_targets().to_vec();
        parameters.extend(parameters.clone());
        parameters.reverse();
        let old: HashMap<_, _> = parameters
            .iter()
            .enumerate()
            .map(|(at, target)| {
                (
                    (target.node, target.control),
                    ParameterSlot::new(plan.id(), at),
                )
            })
            .collect();
        let index = ParameterIndex::new(&parameters, plan.id()).unwrap();
        assert_eq!(
            measure_allocations(|| {
                for (key, value) in &old {
                    assert_eq!(index.get(key), Some(value));
                }
                assert_eq!(
                    index.get(&(NodeSlot::new(usize::MAX), ControlIndex::RESET)),
                    None
                );
            })
            .count_total,
            0
        );
        let mut quote = None;
        assert_eq!(
            measure_allocations(|| quote = Some(
                NoteBindingStorageQuote::for_shape(
                    NoteBindingShape::for_graph(
                        &ir,
                        PreparationEntries::new(parameters.len()),
                        PreparationEntries::new(plan.note_addresses().len())
                    )
                    .unwrap()
                )
                .unwrap()
            ))
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let mut targets = plan.note_targets().to_vec();
        let mut output = None;
        let allocation = measure_allocations(|| {
            output = Some(
                Inputs {
                    ir: &ir,
                    plan_id: plan.id(),
                    node_slots: &tables.node_slots,
                    prepared_slots: &tables.prepared_slots,
                    parameter_targets: &parameters,
                    note_addresses: plan.note_addresses(),
                }
                .bind(&mut targets)
                .unwrap(),
            )
        });
        let output = output.unwrap();
        assert!(output.fault.is_none());
        let actual = STORAGE
            .add(
                STORAGE
                    .bytes::<NoteMagnitudeTarget>(output.note_magnitudes.capacity())
                    .unwrap(),
                STORAGE
                    .bytes::<PreparedTuning>(output.prepared_tunings.capacity())
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(actual, quote.retained_backing_bound());
        assert_eq!(
            allocation.bytes_current,
            i64::try_from(actual.get()).unwrap()
        );
        assert!(allocation.bytes_max <= quote.construction_backing_bound().get());
        assert_eq!(output.prepared_tunings.len(), if distinct { 2 } else { 1 });
        assert_eq!(output.prepared_tunings.capacity(), 2);
    }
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
    let plan = old_plan(&ir);
    let tables = tables(&ir, &plan);
    let roles = [
        "note parameter index",
        "played note islands",
        "note magnitude records",
        "note tuning records",
    ];
    for once in [false, true] {
        for rank in 0..=roles.len() {
            let mut targets = plan.note_targets().to_vec();
            let allocation = measure_allocations(|| {
                let body = || {
                    Inputs {
                        ir: &ir,
                        plan_id: plan.id(),
                        node_slots: &tables.node_slots,
                        prepared_slots: &tables.prepared_slots,
                        parameter_targets: plan.parameter_targets(),
                        note_addresses: plan.note_addresses(),
                    }
                    .bind(&mut targets)
                };
                let result = if once {
                    faults::once_after(PreparationStage::NoteBinding, rank, body)
                } else {
                    faults::after(PreparationStage::NoteBinding, rank, body)
                };
                if rank == roles.len() {
                    assert!(result.unwrap().fault.is_none());
                } else {
                    assert!(
                        matches!(result,Err(PreparationStorageError::Allocation {stage:PreparationStage::NoteBinding,role}) if role==roles[rank])
                    );
                }
            });
            assert_eq!(allocation.bytes_current, 0);
        }
    }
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

#[test]
fn full_lowered_plans_first_faults_and_warnings_match_parent() {
    let profile = post_lowering_tests::profile();
    for ir in [
        graph(false, false, false),
        graph(true, false, false),
        graph(true, true, false),
        graph(true, true, true),
        graph_with_fault(true, true, false, true),
    ] {
        let (validated, paths) = analyzed(&ir);
        let mut warnings = vec![];
        let mut old_warnings = vec![];
        let mut preparation = crate::sample::preparation::NativeSamplerPreparation;
        let mut old_preparation = crate::sample::preparation::NativeSamplerPreparation;
        let new = lower(
            &ir,
            &profile,
            &validated,
            &mut warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: crate::plan::PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut preparation,
            },
        )
        .unwrap();
        let old = lookup_original::lower_original(
            &ir,
            &profile,
            &validated,
            &mut old_warnings,
            ArenaPolicy::Reuse,
            &paths,
            PlanPreparation {
                id: crate::plan::PlanId::FILL,
                sampler_maps: vec![],
                sampler_preparation: &mut old_preparation,
            },
        )
        .unwrap();
        assert_eq!(new.fault, old.fault);
        assert_eq!(new.inserted, old.inserted);
        assert_eq!(warnings, old_warnings);
        assert_eq!(
            new.into_plan(&profile, ir.declarations(), paths.clone())
                .unwrap(),
            old.into_plan(&profile, ir.declarations(), paths).unwrap()
        );
    }
}

#[test]
fn empty_and_unplayed_binding_prices_spare_output_and_skips_zero_reservations() {
    for ir in [
        post_lowering_tests::fixture(0, false, false, false),
        graph(true, true, false),
    ] {
        let plan = old_plan(&ir);
        let tables = tables(&ir, &plan);
        let shape = NoteBindingShape::for_graph(
            &ir,
            PreparationEntries::new(0),
            PreparationEntries::new(0),
        )
        .unwrap();
        let quote = NoteBindingStorageQuote::for_shape(shape).unwrap();
        let mut roles = vec![];
        if shape.magnitudes.get() > 0 {
            roles.push("note magnitude records");
        }
        if shape.tunings.get() > 0 {
            roles.push("note tuning records");
        }
        for once in [false, true] {
            for rank in 0..=roles.len() {
                let allocation = measure_allocations(|| {
                    let body = || {
                        Inputs {
                            ir: &ir,
                            plan_id: plan.id(),
                            node_slots: &tables.node_slots,
                            prepared_slots: &tables.prepared_slots,
                            parameter_targets: &[],
                            note_addresses: &[],
                        }
                        .bind(&mut [])
                    };
                    let result = if once {
                        faults::once_after(PreparationStage::NoteBinding, rank, body)
                    } else {
                        faults::after(PreparationStage::NoteBinding, rank, body)
                    };
                    if rank == roles.len() {
                        let output = result.unwrap();
                        assert!(output.fault.is_none());
                        assert!(output.note_magnitudes.is_empty());
                        assert!(output.prepared_tunings.is_empty());
                        let actual = STORAGE
                            .add(
                                STORAGE
                                    .bytes::<NoteMagnitudeTarget>(output.note_magnitudes.capacity())
                                    .unwrap(),
                                STORAGE
                                    .bytes::<PreparedTuning>(output.prepared_tunings.capacity())
                                    .unwrap(),
                            )
                            .unwrap();
                        assert_eq!(actual, quote.retained_backing_bound());
                    } else {
                        assert!(
                            matches!(result,Err(PreparationStorageError::Allocation {role,..}) if role==roles[rank])
                        );
                    }
                });
                assert_eq!(allocation.bytes_current, 0);
                assert!(allocation.bytes_max <= quote.construction_backing_bound().get());
                if roles.is_empty() {
                    assert_eq!(allocation.count_total, 0);
                }
            }
        }
    }
}
