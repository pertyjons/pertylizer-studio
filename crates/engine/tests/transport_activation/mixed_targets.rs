//! Mixed target binding and partitions.
use super::*;

/// A plan declaring one compiled note producer and one that is not, both admitting indices.
pub(super) fn compiled_and_live_producers() -> CompiledPlan {
    mixed_producers(ExecutionScope::Voice, true)
}

fn mixed_producers(scope: ExecutionScope, compiled_first: bool) -> CompiledPlan {
    mixed_producers_with_source_scope(scope, scope, compiled_first)
}

fn mixed_producers_with_source_scope(
    scope: ExecutionScope,
    source_scope: ExecutionScope,
    compiled_first: bool,
) -> CompiledPlan {
    let compiled = perty_engine::ir::NoteProducerDeclaration {
        compiled: true,
        simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(4),
        simultaneous_holds: EventCount::NONE,
    };
    let live = perty_engine::ir::NoteProducerDeclaration {
        compiled: false,
        simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(4),
        simultaneous_holds: EventCount::measured(4),
    };
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            if source_scope == ExecutionScope::Global && scope == ExecutionScope::Voice {
                IrNodeKind::Sine {
                    frequency: perty_engine::quantities::Hertz::new(220.0).expect("finite"),
                    amplitude: Amplitude::new(1.0).expect("finite"),
                }
            } else {
                IrNodeKind::Constant {
                    level: Amplitude::new(1.0).expect("finite"),
                }
            },
            source_scope,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("not negative"),
                decay: Seconds::new(0.0).expect("not negative"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("not negative"),
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            scope,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, scope)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(perty_engine::ir::PlanDeclarations {
            note_producers: if compiled_first {
                vec![compiled, live]
            } else {
                vec![live, compiled]
            },
            held_notes: perty_engine::quantities::HeldNoteCount::measured(8),
            ..perty_engine::ir::PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan");
    common::admit(&ir, common::profile(TOTAL as u64, ChannelLayout::Mono))
}

#[test]
fn mixed_target_binding_accepts_disjoint_voice_instances_in_both_producer_orders() {
    for compiled_first in [true, false] {
        let plan = mixed_producers(ExecutionScope::Voice, compiled_first);
        let expected_plan = plan.clone();
        let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
        let stream = admitted(&plan, &[note(&plan, 0, true)]);
        let binding = MixedTargetAdmission::admit(plan, stream.clone(), slot)
            .expect("the producers reach separate voice instances");
        assert_eq!(binding.plan(), &expected_plan);
        assert_eq!(binding.stream(), &MixedCompiledInput::Keyed(stream.clone()));
        assert_eq!(binding.compiled_slots(), &[slot]);
        assert_eq!(binding.live_slot(), slot);
        assert_eq!(
            binding.live_producer(),
            ProducerId::new(u16::from(compiled_first))
        );
        let partition = binding.instance_partition();
        assert_eq!(partition.plan_id(), expected_plan.id());
        assert!(!partition.compiled_rows().is_empty());
        assert!(!partition.restoration_groups().is_empty());
        assert_eq!(partition.live_producer(), binding.live_producer());
        assert_eq!(
            partition.compiled_producer(),
            ProducerId::new(u16::from(!compiled_first))
        );

        let all_nodes: BTreeSet<_> = expected_plan
            .ops()
            .iter()
            .filter_map(|op| match op {
                PlanOp::Node(step) => Some(step.node()),
                _ => None,
            })
            .collect();
        let groups = [
            partition.compiled_nodes(),
            partition.live_nodes(),
            partition.shared_sum_nodes(),
            partition.global_nodes(),
        ];
        let partitioned_nodes: BTreeSet<_> = groups
            .iter()
            .flat_map(|group| group.iter().copied())
            .collect();
        assert_eq!(partitioned_nodes, all_nodes);
        assert_eq!(
            groups.iter().map(|group| group.len()).sum::<usize>(),
            all_nodes.len()
        );
        assert!(partition.shared_sum_nodes().iter().any(|node| {
            !expected_plan
                .parameter_targets()
                .iter()
                .any(|row| row.node == *node)
        }));

        let row_groups = [
            partition.compiled_rows(),
            partition.live_rows(),
            partition.shared_sum_rows(),
            partition.global_rows(),
        ];
        let row_indices: BTreeSet<_> = row_groups
            .iter()
            .flat_map(|group| group.iter().map(|row| row.index()))
            .collect();
        assert_eq!(
            row_indices,
            (0..expected_plan.parameter_targets().len()).collect()
        );
        assert_eq!(
            row_groups.iter().map(|group| group.len()).sum::<usize>(),
            expected_plan.parameter_targets().len()
        );
        for group in row_groups {
            assert!(group.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(group.iter().all(|row| row.plan() == expected_plan.id()));
        }
        let restored_rows: BTreeSet<_> = partition
            .restoration_groups()
            .iter()
            .flat_map(|group| {
                let span = group.instances();
                (span.first()..span.first() + span.count())
                    .map(|instance| group.parameter().index() + instance as usize)
            })
            .collect();
        assert_eq!(
            restored_rows,
            partition
                .compiled_rows()
                .iter()
                .map(|row| row.index())
                .collect()
        );
        assert!(partition.restoration_groups().len() <= expected_plan.parameter_addresses().len());
        let group_addresses: BTreeSet<_> = partition
            .restoration_groups()
            .iter()
            .map(|group| group.parameter().index())
            .collect();
        assert_eq!(group_addresses.len(), partition.restoration_groups().len());
        for group in partition.restoration_groups() {
            assert_eq!(group.parameter().plan(), expected_plan.id());
            assert_eq!(
                group.instances().first(),
                if compiled_first { 0 } else { 4 }
            );
            assert_eq!(group.instances().count(), 4);
        }
        let restored_count: usize = partition
            .restoration_groups()
            .iter()
            .map(|group| group.instances().count() as usize)
            .sum();
        assert_eq!(restored_count, partition.compiled_rows().len());

        let target = expected_plan.note_targets()[slot.index()];
        let destinations: Vec<_> = std::iter::once(target.parameter)
            .chain(
                expected_plan
                    .note_magnitudes_of(slot)
                    .iter()
                    .map(|magnitude| magnitude.parameter),
            )
            .collect();
        let note_destination_rows: BTreeSet<_> = destinations
            .iter()
            .flat_map(|first| (0..8).map(|index| first.index() + index))
            .collect();
        assert!(
            partition
                .live_rows()
                .iter()
                .any(|row| !note_destination_rows.contains(&row.index()))
        );
        let compiled_indices = if compiled_first { 0..4 } else { 4..8 };
        let live_indices = if compiled_first { 4..8 } else { 0..4 };
        for first in expected_plan.instance_groups() {
            if expected_plan.sum_groups().contains(first) {
                for index in 0..8 {
                    assert!(
                        partition
                            .shared_sum_nodes()
                            .contains(&NodeSlot::new(first.index() + index))
                    );
                }
            } else {
                for index in compiled_indices.clone() {
                    assert!(
                        partition
                            .compiled_nodes()
                            .contains(&NodeSlot::new(first.index() + index))
                    );
                }
                for index in live_indices.clone() {
                    assert!(
                        partition
                            .live_nodes()
                            .contains(&NodeSlot::new(first.index() + index))
                    );
                }
            }
        }
        for first in destinations {
            for index in compiled_indices.clone() {
                assert!(
                    partition
                        .compiled_rows()
                        .iter()
                        .any(|row| row.index() == first.index() + index)
                );
            }
            for index in live_indices.clone() {
                assert!(
                    partition
                        .live_rows()
                        .iter()
                        .any(|row| row.index() == first.index() + index)
                );
            }
        }
    }
}

#[test]
fn mixed_instance_partition_keeps_a_global_upstream_source_separate() {
    let plan =
        mixed_producers_with_source_scope(ExecutionScope::Voice, ExecutionScope::Global, true);
    let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let stream = admitted(&plan, &[note(&plan, 0, true)]);
    let binding = MixedTargetAdmission::admit(plan, stream, slot)
        .expect("the note destinations still address separate voice instances");
    let partition = binding.instance_partition();
    assert_eq!(partition.global_nodes().len(), 1);
    assert!(!partition.global_rows().is_empty());
    let restored_rows: BTreeSet<_> = partition
        .restoration_groups()
        .iter()
        .flat_map(|group| {
            let span = group.instances();
            (span.first()..span.first() + span.count())
                .map(|instance| group.parameter().index() + instance as usize)
        })
        .collect();
    assert!(
        partition
            .global_rows()
            .iter()
            .all(|row| !restored_rows.contains(&row.index()))
    );
    assert!(
        partition
            .compiled_nodes()
            .iter()
            .all(|node| !partition.global_nodes().contains(node))
    );
    assert!(
        partition
            .live_nodes()
            .iter()
            .all(|node| !partition.global_nodes().contains(node))
    );
}

#[test]
fn mixed_instance_partition_includes_per_voice_widening_steps() {
    const STEREO_MONITOR: NodeId = NodeId::new(31);
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("finite"),
                decay: Seconds::new(0.0).expect("finite"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("finite"),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(
            STEREO_MONITOR,
            IrNodeKind::StereoMonitor,
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (STEREO_MONITOR, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (STEREO_MONITOR, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(perty_engine::ir::PlanDeclarations {
            note_producers: vec![
                perty_engine::ir::NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(4),
                    simultaneous_holds: EventCount::NONE,
                },
                perty_engine::ir::NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: perty_engine::quantities::HeldNoteCount::measured(4),
                    simultaneous_holds: EventCount::measured(4),
                },
            ],
            held_notes: perty_engine::quantities::HeldNoteCount::measured(8),
            ..perty_engine::ir::PlanDeclarations::default()
        })
        .build()
        .expect("a readable stereo voice plan");
    let plan = common::admit(&ir, common::profile(TOTAL as u64, ChannelLayout::Stereo));
    let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let stream = admitted(&plan, &[note(&plan, 0, true)]);
    let binding = MixedTargetAdmission::admit(plan, stream, slot)
        .expect("the note destinations are still disjoint");
    let plan = binding.plan();
    let grouped: BTreeSet<_> = plan
        .instance_groups()
        .iter()
        .flat_map(|first| (0..8).map(|index| NodeSlot::new(first.index() + index)))
        .collect();
    let partition = binding.instance_partition();
    assert!(
        partition
            .compiled_nodes()
            .iter()
            .any(|node| !grouped.contains(node))
    );
    assert!(
        partition
            .live_nodes()
            .iter()
            .any(|node| !grouped.contains(node))
    );
}

#[test]
fn mixed_stream_opens_split_owners_from_the_bound_plan_and_stream() {
    for compiled_first in [true, false] {
        let plan = mixed_producers(ExecutionScope::Voice, compiled_first);
        let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
        let stream = admitted(&plan, &[note(&plan, 0, true)]);
        let binding = MixedTargetAdmission::admit(plan, stream.clone(), slot)
            .expect("the targets are disjoint");
        let owner =
            MixedJoinedStream::open(binding, ORIGIN).expect("the bound split stream prepares");
        let control = owner.control();
        let audio = owner.audio();

        assert!(std::ptr::eq(
            control.instance_partition(),
            audio.instance_partition()
        ));

        assert_eq!(control.plan().id(), stream.plan());
        assert_eq!(control.stream(), &MixedCompiledInput::Keyed(stream.clone()));
        assert_eq!(control.compiled_slots(), &[slot]);
        assert_eq!(control.anchor(), ORIGIN);
        assert_eq!(control.epoch(), audio.epoch());
        assert_eq!(control.table_id(), audio.table_id());
        assert_eq!(
            control.compiled_producer(),
            ProducerId::new(u16::from(!compiled_first))
        );
        assert_eq!(
            audio.live_producer(),
            ProducerId::new(u16::from(compiled_first))
        );
        assert_eq!(audio.live_slot(), slot);
        let expected_epoch = control.epoch();
        let expected_table = control.table_id();
        owner
            .check_bound_stamp()
            .expect("the bound stream stamps inside the compiled range");
        let prepared = owner
            .prepare_initial()
            .expect("the bound first schedule seals");
        assert_eq!(prepared.event_count(), 1);
        assert_eq!(prepared.outstanding_count(), 1);
        assert_eq!(prepared.epoch(), expected_epoch);
        assert_eq!(prepared.table_id(), expected_table);

        let plan = mixed_producers(ExecutionScope::Voice, compiled_first);
        let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
        let stream = admitted(&plan, &[note(&plan, 0, true), note(&plan, 1, false)]);
        let binding = MixedTargetAdmission::admit(plan, stream, slot)
            .expect("the paired stream keeps its disjoint targets");
        let prepared = MixedJoinedStream::open(binding, ORIGIN)
            .expect("the paired stream opens")
            .prepare_initial()
            .expect("the paired schedule seals");
        assert_eq!(prepared.event_count(), 2);
        assert_eq!(prepared.outstanding_count(), 0);
    }
}

#[test]
fn mixed_bound_pairing_check_refuses_over_emission_without_minting() {
    let plan = compiled_and_live_producers();
    let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let events: Vec<_> = (0..5).map(|position| note(&plan, position, true)).collect();
    let stream = admitted(&plan, &events);
    let binding = MixedTargetAdmission::admit(plan, stream, slot).expect("targets are disjoint");
    let owner = MixedJoinedStream::open(binding, ORIGIN).expect("stream prepares");

    assert!(matches!(
        owner.check_bound_stamp(),
        Err(MixedInitialPrepareError::Schedule(
            perty_engine::schedule::SchedulePrepareError::Identity {
                event_index: 4,
                source: perty_engine::identity::IdentityError::ProducerOverEmitted { .. }
            }
        ))
    ));
    let table = owner.control().table_id();
    let Err(failure) = owner.prepare_initial() else {
        panic!("the fifth note must over-emit the four-token compiled span");
    };
    let (error, retained) = *failure;
    assert!(matches!(
        error,
        MixedInitialPrepareError::Schedule(
            perty_engine::schedule::SchedulePrepareError::Identity {
                event_index: 4,
                source: perty_engine::identity::IdentityError::ProducerOverEmitted { .. }
            }
        )
    ));
    assert_eq!(retained.control().table_id(), table);
    assert!(matches!(
        retained.check_bound_stamp(),
        Err(MixedInitialPrepareError::Schedule(
            perty_engine::schedule::SchedulePrepareError::Identity {
                event_index: 4,
                source: perty_engine::identity::IdentityError::ProducerOverEmitted { .. }
            }
        ))
    ));
}

#[test]
fn mixed_target_binding_refuses_a_shared_global_node() {
    let plan = mixed_producers(ExecutionScope::Global, true);
    let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let stream = admitted(&plan, &[note(&plan, 0, true)]);
    assert!(matches!(
        MixedTargetAdmission::admit(plan, stream, slot)
            .expect_err("a global node is shared")
            .reason(),
        MixedTargetError::SharedNode { .. }
    ));
}

#[test]
fn mixed_target_binding_refuses_unaccounted_writers_and_foreign_inputs() {
    let plan = compiled_and_live_producers();
    let slot = plan.resolve_note(ENVELOPE).expect("playable envelope");
    let parameter = plan.parameter_addresses()[0].slot;
    let value = plan.parameter_targets()[parameter.index()].base;
    let stream = admitted(
        &plan,
        &[PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::SetParameter {
                slot: parameter,
                value,
            },
        )],
    );
    assert_eq!(
        MixedTargetAdmission::admit(plan.clone(), stream, slot)
            .expect_err("an unaccounted writer is refused")
            .reason(),
        MixedTargetError::UnsupportedCompiledWriter { event_index: 0 }
    );

    let foreign = compiled_and_live_producers();
    let foreign_slot = foreign.resolve_note(ENVELOPE).expect("playable envelope");
    let foreign_stream = admitted(&foreign, &[note(&foreign, 0, true)]);
    let expected_foreign_stream = foreign_stream.clone();
    let refusal = MixedTargetAdmission::admit(plan.clone(), foreign_stream, slot)
        .expect_err("a foreign stream is refused");
    assert_eq!(refusal.reason(), MixedTargetError::ForeignPlan);
    let (recovered_plan, recovered_stream, recovered_slot) = refusal.into_inputs();
    assert_eq!(recovered_plan, plan);
    assert_eq!(
        recovered_stream,
        MixedCompiledInput::Keyed(expected_foreign_stream)
    );
    let MixedCompiledInput::Keyed(recovered_stream) = recovered_stream else {
        panic!("keyed admission must return its original input family");
    };
    assert_eq!(recovered_slot, slot);
    let recovered = MixedTargetAdmission::admit(foreign, recovered_stream, foreign_slot)
        .expect("the original stream can be rebound to its plan");
    assert_eq!(recovered.live_slot(), foreign_slot);
    let quiet = admitted(&plan, &[]);
    assert_eq!(
        MixedTargetAdmission::admit(plan, quiet, foreign_slot)
            .expect_err("a foreign live slot is refused")
            .reason(),
        MixedTargetError::ForeignPlan
    );
}
