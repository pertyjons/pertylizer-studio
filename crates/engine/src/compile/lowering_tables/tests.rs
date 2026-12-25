use super::*;
use crate::{
    compile::storage::faults,
    compile::{lookup_original, lowering_tables_original, post_lowering_tests},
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
fn parent(ir: &GraphIr) -> (Lowered, crate::latency::PathLatencies) {
    let (v, p) = analyzed(ir);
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
fn bindings(ir: &GraphIr, rows: &Lowered) -> lookup::NodeBindings<NodeSlot> {
    let (v, p) = analyzed(ir);
    let mut lookup = lookup::PrimaryLookups::new(ir, &v, &p).unwrap();
    for (id, _, slot) in &rows.authored_state_nodes {
        let _ = lookup.node_slots.insert(*id, *slot).unwrap();
    }
    lookup.node_slots
}
fn fill(shape: LoweringTableShape, rows: &Lowered) -> Result<Initial, PreparationStorageError> {
    let mut out = Initial::for_shape(shape)?;
    for row in &rows.parameter_targets {
        push(&mut out.parameter_targets, *row, Role::Parameters)?;
    }
    for row in &rows.parameter_addresses {
        push(&mut out.parameter_addresses, *row, Role::ParameterAddresses)?;
    }
    for row in &rows.taps {
        push(&mut out.taps, *row, Role::Taps)?;
    }
    for row in &rows.tap_addresses {
        push(&mut out.tap_addresses, *row, Role::TapAddresses)?;
    }
    for row in &rows.note_targets {
        push(&mut out.note_targets, *row, Role::Notes)?;
    }
    for row in &rows.note_addresses {
        push(&mut out.note_addresses, *row, Role::NoteAddresses)?;
    }
    for row in &rows.instance_groups {
        push(&mut out.instance_groups, *row, Role::InstanceGroups)?;
    }
    for row in &rows.sum_groups {
        push(&mut out.sum_groups, *row, Role::SumGroups)?;
    }
    Ok(out)
}
fn bytes(
    out: &Initial,
    all: &[StateRow],
    nonvoice: &[StateRow],
    all_capacity: usize,
    nonvoice_capacity: usize,
) -> PreparedBytes {
    assert!(all.len() <= all_capacity && nonvoice.len() <= nonvoice_capacity);
    let mut total = PreparedBytes::NONE;
    for term in [
        STORAGE
            .bytes::<ParameterTarget>(out.parameter_targets.capacity())
            .unwrap(),
        STORAGE
            .bytes::<ParameterAddress>(out.parameter_addresses.capacity())
            .unwrap(),
        STORAGE
            .bytes::<crate::plan::TapTarget>(out.taps.capacity())
            .unwrap(),
        STORAGE
            .bytes::<crate::plan::TapAddress>(out.tap_addresses.capacity())
            .unwrap(),
        STORAGE
            .bytes::<NoteTarget>(out.note_targets.capacity())
            .unwrap(),
        STORAGE
            .bytes::<NoteAddress>(out.note_addresses.capacity())
            .unwrap(),
        STORAGE
            .bytes::<NodeSlot>(out.instance_groups.capacity())
            .unwrap(),
        STORAGE
            .bytes::<NodeSlot>(out.sum_groups.capacity())
            .unwrap(),
        STORAGE.bytes::<StateRow>(all_capacity).unwrap(),
        STORAGE.bytes::<StateRow>(nonvoice_capacity).unwrap(),
    ] {
        total = STORAGE.add(total, term).unwrap();
    }
    total
}
#[test]
fn helper_algorithms_values_order_and_actual_backing_match_parent() {
    for ir in [
        graph(3, true, false, false),
        graph(1, false, false, true),
        post_lowering_tests::fixture(2, false, false, true),
        global_monitor(),
    ] {
        let (v, p) = analyzed(&ir);
        let (rows, _) = parent(&ir);
        let slots = bindings(&ir, &rows);
        let original_order = lowering_tables_original::order(&ir, &v);
        let original_taps = lowering_tables_original::tapped(&rows.taps);
        let original_states = lowering_tables_original::states(&ir, bindings(&ir, &rows));
        let mut quote = None;
        assert_eq!(
            measure_allocations(
                || quote = Some(LoweringTableStorageQuote::for_graph(&ir, &p).unwrap())
            )
            .count_total,
            0
        );
        let quote = quote.unwrap();
        let shape = LoweringTableShape::for_graph(&ir, &p).unwrap();
        let mut held = None;
        let allocation = measure_allocations(|| {
            let initial = fill(shape, &rows).unwrap();
            let order = walk_order(&ir, &v).unwrap();
            let tapped = tap_reads(&initial.taps).unwrap();
            let states = state_rows(&ir, &slots).unwrap();
            assert_eq!(order, original_order);
            assert_eq!(tapped, original_taps);
            assert_eq!(states, original_states);
            held = Some((initial, states));
        });
        let (initial, (all, nv)) = held.unwrap();
        let actual = bytes(&initial, &all, &nv, all.capacity(), nv.capacity());
        assert_eq!(actual, quote.retained_backing_bound());
        assert_eq!(
            allocation.bytes_current,
            i64::try_from(actual.get()).unwrap()
        );
        assert!(allocation.bytes_max <= quote.construction_backing_bound().get());
        assert_eq!(initial.parameter_targets, rows.parameter_targets);
        assert_eq!(initial.parameter_addresses, rows.parameter_addresses);
        assert_eq!(initial.taps, rows.taps);
        assert_eq!(initial.tap_addresses, rows.tap_addresses);
        assert_eq!(initial.note_targets, rows.note_targets);
        assert_eq!(initial.note_addresses, rows.note_addresses);
        assert_eq!(initial.instance_groups, rows.instance_groups);
        assert_eq!(initial.sum_groups, rows.sum_groups);
        if ir
            .nodes()
            .iter()
            .any(|node| node.scope() == ExecutionScope::Voice)
            && ir.voice_instances().get() == 1
            && !ir.declarations().stealing.steals()
        {
            assert!(initial.sum_groups.capacity() > initial.sum_groups.len());
            assert!(initial.instance_groups.capacity() > initial.instance_groups.len());
        }
        assert_eq!(
            measure_allocations(|| {
                let mut actual = slots.entries();
                for (id, _, slot) in &rows.authored_state_nodes {
                    assert_eq!(actual.next(), Some((*id, *slot)));
                }
                assert_eq!(actual.next(), None);
            })
            .count_total,
            0
        );
    }
}
#[test]
fn all_twelve_positive_reservations_refuse_cleanly_in_both_fault_modes() {
    let ir = graph(3, true, false, false);
    let (v, p) = analyzed(&ir);
    let (rows, _) = parent(&ir);
    let slots = bindings(&ir, &rows);
    let shape = LoweringTableShape::for_graph(&ir, &p).unwrap();
    assert!(
        p.edges()
            .iter()
            .any(|e| e.compensation() != FrameCount::ZERO)
    );
    assert!(!rows.sum_groups.is_empty());
    assert_eq!(rows.instance_groups.len(), 9);
    assert_eq!(rows.taps.len(), 3);
    assert_eq!(rows.tap_addresses.len(), 1);
    assert_eq!(rows.note_targets.len(), 1);
    let roles = [
        Role::Parameters,
        Role::ParameterAddresses,
        Role::Taps,
        Role::TapAddresses,
        Role::Notes,
        Role::NoteAddresses,
        Role::InstanceGroups,
        Role::SumGroups,
        Role::Order,
        Role::TapReads,
        Role::Authored,
        Role::NonVoice,
    ];
    for once in [false, true] {
        for rank in 0..=roles.len() {
            let allocation = measure_allocations(|| {
                let body = || {
                    let initial = fill(shape, &rows)?;
                    let _order = walk_order(&ir, &v)?;
                    let _tapped = tap_reads(&initial.taps)?;
                    let _states = state_rows(&ir, &slots)?;
                    Ok::<_, PreparationStorageError>(())
                };
                let result = if once {
                    faults::once_after(PreparationStage::LoweringTables, rank, body)
                } else {
                    faults::after(PreparationStage::LoweringTables, rank, body)
                };
                if rank == roles.len() {
                    assert!(result.is_ok());
                } else {
                    assert!(
                        matches!(result,Err(PreparationStorageError::Allocation{stage:PreparationStage::LoweringTables,role})if role==roles[rank].name())
                    );
                }
            });
            assert_eq!(allocation.bytes_current, 0);
        }
    }
}
#[test]
fn complete_plan_fault_warning_and_valid_fixture_audio_match_parent() {
    let profile = post_lowering_tests::profile();
    for ir in [
        graph(3, true, false, false),
        graph(1, false, false, true),
        graph(0, false, false, false),
        graph(3, true, true, false),
        post_lowering_tests::fixture(2, false, false, true),
        global_monitor(),
    ] {
        let (v, p) = analyzed(&ir);
        let mut warnings = vec![];
        let mut old_warnings = vec![];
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
            assert!(a.iter().all(|sample| sample.is_finite()));
            assert!(b.iter().all(|sample| sample.is_finite()));
            if ir.nodes().iter().any(|node| node.id() == NodeId::new(90)) {
                assert!(a.iter().any(|sample| *sample != 0.0));
            }
            assert_eq!(
                a.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
            );
        }
    }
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
    let ir = graph(3, true, false, false);
    let (rows, _) = parent(&ir);
    assert!(matches!(
        fill(shape, &rows),
        Err(PreparationStorageError::Capacity {
            stage: PreparationStage::LoweringTables,
            role: "lowering parameter rows"
        })
    ));
}
