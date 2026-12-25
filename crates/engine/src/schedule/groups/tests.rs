use super::*;
use crate::{
    identity::{IdentityTable, ProducerId},
    ir::NodeId,
    quantities::{Cents, MidiNote, Velocity},
};
fn edge(plan: &CompiledPlan, node: u32, at: u64, on: bool) -> PlanEvent {
    let slot = plan.resolve_note(NodeId::new(node)).unwrap();
    let key = MidiNote::new(60).unwrap();
    PlanEvent::new(
        PlanPosition::new(at),
        if on {
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            }
        } else {
            CompiledPayload::NoteOff { slot, key }
        },
    )
}
fn placed(events: &[PlanEvent]) -> Vec<CompiledEvent> {
    events
        .iter()
        .map(|e| CompiledEvent::new(SampleTime::new(e.position().as_u64()), e.payload()))
        .collect()
}
#[test]
fn keyed_admission_and_stamping_refuse_shared_group_overclaim_despite_idle_other_group() {
    let plan = crate::identity::grouped_plan_for_tests();
    for second_target in [2, 22] {
        let events = [edge(&plan, 2, 0, true), edge(&plan, second_target, 1, true)];
        let expected_group = plan
            .note_voice_group(plan.resolve_note(NodeId::new(2)).unwrap())
            .unwrap();
        assert!(matches!(AdmittedCompiledStream::admit(&plan, &events),
            Err(CompiledStreamError::GroupIdentity { event_index: 1, source: IdentityError::GroupCapacity { instrument, .. } }) if instrument == expected_group));
        let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
        let before = format!("{table:?}");
        assert!(matches!(
            stamp_into(
                &mut table,
                &plan,
                StreamEpoch::from_raw(0),
                &placed(&events)
            ),
            Err(SchedulePrepareError::Identity {
                event_index: 1,
                source: IdentityError::GroupCapacity { .. }
            })
        ));
        assert_eq!(format!("{table:?}"), before);
    }
    // A release at the same position frees A; a separate B may remain held.
    let events = [
        edge(&plan, 2, 0, true),
        edge(&plan, 12, 0, true),
        edge(&plan, 2, 10, false),
        edge(&plan, 22, 10, true),
        edge(&plan, 12, 20, false),
        edge(&plan, 22, 20, false),
    ];
    let _admitted = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let (_, outstanding) = stamp_into(
        &mut table,
        &plan,
        StreamEpoch::from_raw(0),
        &placed(&events),
    )
    .unwrap();
    assert!(outstanding.is_empty());
}
#[test]
fn group_check_is_read_only_and_requires_the_actual_producers_grant() {
    let plan = crate::identity::grouped_plan_for_tests();
    let a = plan.resolve_note(NodeId::new(2)).unwrap();
    let b = plan.resolve_note(NodeId::new(12)).unwrap();
    let mut book = OpenNotes::new(3, crate::ir::StealingPolicy::None);
    assert_eq!(
        book.open_at(0, NoteAddress::keyed(a, MidiNote::new(60).unwrap()), ()),
        Opened::Admitted
    );
    let before = book.entries.clone();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert!(matches!(
                check(&book, &plan, ProducerId::new(0), 1, a),
                Err(IdentityError::GroupCapacity { .. })
            ));
            assert!(matches!(
                check(&book, &plan, ProducerId::new(1), 1, b),
                Err(IdentityError::GroupNotGranted { .. })
            ));
        }),
        0
    );
    assert_eq!(book.entries, before);
    // An expired entry is ignored without purging the original book.
    book.entries[0].ends = Some(2);
    let before = book.entries.clone();
    check(&book, &plan, ProducerId::new(0), 2, a).unwrap();
    assert_eq!(book.entries, before);
}
#[test]
fn grouped_public_stamp_rolls_back_a_partial_mint_against_preexisting_holds() {
    let plan = crate::identity::grouped_plan_for_tests();
    let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let a = plan.resolve_note(NodeId::new(2)).unwrap();
    let held = table
        .mint_keyed(ProducerId::new(0), a, MidiNote::new(60).unwrap())
        .unwrap();
    let before = format!("{table:?}");
    // The book alone accepts B then A, but the actual table already holds A.
    let events = [edge(&plan, 12, 0, true), edge(&plan, 2, 1, true)];
    let _admitted = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    assert!(matches!(
        stamp_into(
            &mut table,
            &plan,
            StreamEpoch::from_raw(0),
            &placed(&events)
        ),
        Err(SchedulePrepareError::Identity {
            event_index: 1,
            source: IdentityError::GroupCapacity { .. }
        })
    ));
    assert_eq!(format!("{table:?}"), before);
    assert_eq!(table.resolve(held), crate::identity::Resolution::Live);
    let _new_note = table
        .mint_keyed(
            ProducerId::new(0),
            plan.resolve_note(NodeId::new(12)).unwrap(),
            MidiNote::new(60).unwrap(),
        )
        .unwrap();
}
#[test]
fn keyed_and_exact_admission_apply_the_same_group_limit() {
    use exact::{
        AdmittedExactCompiledStream, ExactCompiledPayload, ExactCompiledStreamError,
        ExactNoteIssuer, ExactPlanEvent,
    };
    let plan = crate::identity::grouped_plan_for_tests();
    for second in [2, 12, 22] {
        let mut issuer = ExactNoteIssuer::new().unwrap();
        let input = [edge(&plan, 2, 0, true), edge(&plan, second, 1, true)];
        let events: Vec<_> = input
            .iter()
            .map(|event| {
                let CompiledPayload::NoteOn {
                    slot,
                    key,
                    velocity,
                } = event.payload()
                else {
                    unreachable!()
                };
                ExactPlanEvent::new(
                    event.position(),
                    ExactCompiledPayload::NoteOn {
                        slot,
                        key,
                        velocity,
                        note: issuer.issue().unwrap(),
                        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                    },
                )
            })
            .collect();
        let result = AdmittedExactCompiledStream::admit(&plan, &issuer, &events);
        if second == 12 {
            let _admitted = result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(ExactCompiledStreamError::Lifecycle(
                    SchedulePrepareError::Identity {
                        event_index: 1,
                        source: IdentityError::GroupCapacity { .. }
                    }
                ))
            ));
        }
    }
}
#[test]
fn grouped_lifetimes_reject_orphans_and_preserve_order_check_priority() {
    let plan = crate::identity::grouped_plan_for_tests();
    assert!(matches!(
        AdmittedCompiledStream::admit(&plan, &[edge(&plan, 2, 0, false)]),
        Err(CompiledStreamError::GroupedLifetime {
            event_index: 0,
            fault: GroupedLifetimeFault::Release
        })
    ));
    let bend = PlanEvent::new(
        PlanPosition::ZERO,
        CompiledPayload::Bend {
            slot: plan.resolve_note(NodeId::new(2)).unwrap(),
            key: MidiNote::new(60).unwrap(),
            cents: Cents::new(1.0).unwrap(),
        },
    );
    assert!(matches!(
        AdmittedCompiledStream::admit(&plan, &[bend]),
        Err(CompiledStreamError::GroupedLifetime {
            fault: GroupedLifetimeFault::Expression,
            ..
        })
    ));
    assert!(matches!(
        AdmittedCompiledStream::admit(&plan, &[edge(&plan, 2, 10, true), bend]),
        Err(CompiledStreamError::EventsOutOfOrder { event_index: 1, .. })
    ));
}
#[test]
fn keyed_admission_quote_covers_actual_peak_and_each_allocation_refusal_frees_scratch() {
    let plan = crate::identity::grouped_plan_for_tests();
    let input = [
        edge(&plan, 2, 0, true),
        edge(&plan, 12, 1, true),
        edge(&plan, 2, 10, false),
        edge(&plan, 12, 11, false),
    ];
    let mut quote = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            quote = Some(
                CompiledAdmissionStorageQuote::for_plan(
                    &plan,
                    ScheduleEventCount::new(input.len()),
                )
                .unwrap(),
            );
        }),
        0
    );
    let quote = quote.unwrap();
    let mut retained = None;
    let info = crate::tests::render_allocation::measure_allocations(|| {
        retained = Some(AdmittedCompiledStream::admit(&plan, &input).unwrap());
    });
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(
        u64::try_from(info.bytes_current).unwrap(),
        quote.retained_backing_bound().get()
    );
    assert_eq!(info.count_total, 3);
    for after in 0..3 {
        let info = crate::tests::render_allocation::measure_allocations(|| {
            assert!(matches!(
                storage::faults::after(after, || AdmittedCompiledStream::admit(&plan, &input)),
                Err(CompiledStreamError::Storage(
                    ScheduleStorageError::Allocation(_)
                ))
            ));
        });
        assert_eq!(info.bytes_current, 0);
    }
}

#[test]
fn grouped_stamp_refuses_an_unbound_or_foreign_table_before_copying() {
    let plan = crate::identity::grouped_plan_for_tests();
    let other = crate::identity::grouped_plan_for_tests();
    for mut table in [
        IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap(),
        IdentityTable::from_admitted_plan(&other).unwrap(),
    ] {
        let before = format!("{table:?}");
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert_eq!(
                    stamp_into(&mut table, &plan, StreamEpoch::from_raw(0), &[]),
                    Err(SchedulePrepareError::GroupPlanBinding)
                );
            }),
            0
        );
        assert_eq!(format!("{table:?}"), before);
    }
}
#[test]
fn grouped_stamp_pure_bound_includes_the_complete_transaction_candidate() {
    let plan = crate::identity::grouped_plan_for_tests();
    let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let events = placed(&[edge(&plan, 2, 0, true), edge(&plan, 12, 1, true)]);
    let mut bound = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            bound = Some(
                stamp_into_storage_bound(&table, &plan, ScheduleEventCount::new(events.len()))
                    .unwrap(),
            );
        }),
        0
    );
    let bound = bound.unwrap();
    assert!(
        bound
            > ScheduleStorageQuote::for_plan(&plan, ScheduleEventCount::new(events.len()))
                .unwrap()
                .construction_backing_bound()
    );
    let mut result = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        result = Some(stamp_into(&mut table, &plan, StreamEpoch::from_raw(0), &events).unwrap());
    });
    assert!(measured.bytes_max <= bound.get());
    assert_eq!(result.unwrap().1.len(), 2);
}

#[test]
fn grouped_stamp_copy_and_schedule_allocation_faults_leave_original_unchanged() {
    let plan = crate::identity::grouped_plan_for_tests();
    let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
    let events = placed(&[edge(&plan, 2, 0, true), edge(&plan, 12, 1, true)]);
    let before = format!("{table:?}");
    for after in 0..2 {
        let info = crate::tests::render_allocation::measure_allocations(|| {
            assert!(matches!(
                crate::identity::fail_storage_after(after, || stamp_into(
                    &mut table,
                    &plan,
                    StreamEpoch::from_raw(0),
                    &events
                )),
                Err(SchedulePrepareError::IdentityStorage(_))
            ));
        });
        assert_eq!(info.bytes_current, 0);
        assert_eq!(format!("{table:?}"), before);
    }
    for after in 0..5 {
        let info = crate::tests::render_allocation::measure_allocations(|| {
            assert!(matches!(
                storage::faults::after(after, || stamp_into(
                    &mut table,
                    &plan,
                    StreamEpoch::from_raw(0),
                    &events
                )),
                Err(SchedulePrepareError::Storage(_))
            ));
        });
        assert_eq!(info.bytes_current, 0);
        assert_eq!(format!("{table:?}"), before);
    }
}

#[test]
fn complete_structural_and_pairing_checks_precede_group_capacity_faults() {
    let plan = crate::identity::grouped_plan_for_tests();
    let foreign = crate::identity::grouped_plan_for_tests();
    for (last, foreign_fault) in [
        (edge(&foreign, 2, 2, true), true),
        (edge(&plan, 12, 2, false), false),
    ] {
        let input = [edge(&plan, 2, 0, true), edge(&plan, 22, 1, true), last];
        let mut table = IdentityTable::from_admitted_plan(&plan).unwrap();
        let before = format!("{table:?}");
        let result = stamp_into(&mut table, &plan, StreamEpoch::from_raw(0), &placed(&input));
        if foreign_fault {
            assert!(matches!(
                result,
                Err(SchedulePrepareError::ForeignPlan { event_index: 2, .. })
            ));
            assert!(matches!(
                AdmittedCompiledStream::admit(&plan, &input),
                Err(CompiledStreamError::ForeignPlan { event_index: 2, .. })
            ));
        } else {
            assert!(matches!(
                result,
                Err(SchedulePrepareError::UnmatchedRelease { event_index: 2 })
            ));
        }
        assert_eq!(format!("{table:?}"), before);
    }
}
