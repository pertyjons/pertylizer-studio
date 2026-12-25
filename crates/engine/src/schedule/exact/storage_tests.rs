use super::*;
use crate::schedule::storage_fixture as fixture;
use crate::{
    identity::IdentityTable,
    ir::StealingPolicy,
    quantities::{Cents, MidiNote},
    schedule::storage as arrays,
    time::FrameCount,
};
fn events(plan: &CompiledPlan, issuer: &mut ExactNoteIssuer, pairs: usize) -> Vec<ExactPlanEvent> {
    let mut out = Vec::new();
    for index in 0..pairs {
        let note = issuer.issue().unwrap();
        let compiled = fixture::event(plan, u64::try_from(index * 100).unwrap(), true, 60);
        let crate::schedule::CompiledPayload::NoteOn {
            slot,
            key,
            velocity,
        } = compiled.payload()
        else {
            unreachable!()
        };
        out.push(ExactPlanEvent::new(
            PlanPosition::new(u64::try_from(index * 100).unwrap()),
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                velocity,
                note,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        ));
        out.push(ExactPlanEvent::new(
            PlanPosition::new(u64::try_from(index * 100 + 30).unwrap()),
            ExactCompiledPayload::NoteOff { slot, key, note },
        ));
    }
    out
}
#[test]
fn complete_exact_admission_results_and_first_errors_match_frozen_parent() {
    let mut state = 0xa164_3579_u32;
    for policy in [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        StealingPolicy::SameNote {
            fade: FrameCount::ZERO,
        },
    ] {
        let plan = fixture::plan(policy, 2);
        let mut issuer = ExactNoteIssuer::new().unwrap();
        let references: Vec<_> = (0..8).map(|_| issuer.issue().unwrap()).collect();
        let crate::schedule::CompiledPayload::NoteOn {
            slot,
            key,
            velocity,
        } = fixture::event(&plan, 0, true, 60).payload()
        else {
            unreachable!()
        };
        for case in 0..400 {
            let mut input = Vec::new();
            let mut now = 0;
            for _ in 0..case % 40 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                now += u64::from(state % 13);
                let note = references[usize::try_from((state >> 8) % 8).unwrap()];
                let key = MidiNote::new(60 + u8::try_from((state >> 16) % 3).unwrap()).unwrap();
                let payload = match (state >> 24) % 4 {
                    0 => ExactCompiledPayload::NoteOn {
                        slot,
                        key,
                        velocity,
                        note,
                        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                    },
                    1 => ExactCompiledPayload::NoteOff { slot, key, note },
                    _ => ExactCompiledPayload::Bend {
                        slot,
                        key,
                        note,
                        cents: Cents::new(1.0).unwrap(),
                    },
                };
                input.push(ExactPlanEvent::new(PlanPosition::new(now), payload));
            }
            if case % 7 == 0 {
                input.reverse();
            }
            assert_eq!(
                AdmittedExactCompiledStream::admit(&plan, &issuer, &input),
                storage_original::admit(&plan, &issuer, &input)
            );
            let input = events(&plan, &mut issuer, case % 30);
            assert_eq!(
                AdmittedExactCompiledStream::admit(&plan, &issuer, &input),
                storage_original::admit(&plan, &issuer, &input)
            );
        }
        let mut foreign = ExactNoteIssuer::new().unwrap();
        let other = foreign.issue().unwrap();
        let input = [ExactPlanEvent::new(
            PlanPosition::ZERO,
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                velocity,
                note: other,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        )];
        assert_eq!(
            AdmittedExactCompiledStream::admit(&plan, &issuer, &input),
            storage_original::admit(&plan, &issuer, &input)
        );
    }
}
#[test]
fn every_exact_array_and_identity_reservation_fault_cleans_up_and_preserves_issued_ids() {
    for policy in [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
    ] {
        let plan = fixture::plan(policy, 1);
        let mut issuer = ExactNoteIssuer::new().unwrap();
        let input = events(&plan, &mut issuer, 1);
        let allocations = if policy == StealingPolicy::None {
            8
        } else {
            11
        };
        for after in 0..allocations {
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    let error = arrays::faults::after(after, || {
                        AdmittedExactCompiledStream::admit(&plan, &issuer, &input)
                    })
                    .unwrap_err();
                    assert!(matches!(
                        error,
                        ExactCompiledStreamError::Storage(ScheduleStorageError::Allocation(_))
                            | ExactCompiledStreamError::Lifecycle(SchedulePrepareError::Storage(
                                ScheduleStorageError::Allocation(_)
                            ))
                    ));
                }),
                u64::try_from(2 * after + if after >= 2 { 4 } else { 0 }).unwrap()
            );
        }
        for after in 0..2 {
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    let error = crate::identity::fail_storage_after(after, || {
                        AdmittedExactCompiledStream::admit(&plan, &issuer, &input)
                    })
                    .unwrap_err();
                    assert!(matches!(
                        error,
                        ExactCompiledStreamError::Partition(
                            crate::identity::IdentityError::Storage(
                                crate::identity::IdentityStorageError::Allocation(_)
                            )
                        )
                    ));
                }),
                u64::try_from(4 + after * 2).unwrap()
            );
        }
        let before = IdentityTable::from_admitted_ranges(&[]).unwrap().id();
        assert!(
            arrays::faults::after(2, || AdmittedExactCompiledStream::admit(
                &plan, &issuer, &input
            ))
            .is_err()
        );
        let after = IdentityTable::from_admitted_ranges(&[]).unwrap().id();
        assert!(after.as_u64() > before.as_u64() + 1);
        let quote =
            ExactAdmissionStorageQuote::for_plan(&plan, ScheduleEventCount::new(input.len()))
                .unwrap();
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                let _quote = ExactAdmissionStorageQuote::for_plan(
                    &plan,
                    ScheduleEventCount::new(input.len()),
                )
                .unwrap();
            }),
            0
        );
        let admitted = AdmittedExactCompiledStream::admit(&plan, &issuer, &input).unwrap();
        assert_eq!(
            admitted.retained_backing_bytes().unwrap(),
            quote.retained_backing_bound()
        );
    }
}
#[test]
fn sorted_reference_insert_guards_and_overflow_quotes_refuse_without_mutating_contents() {
    let mut out = arrays::reserve(1, "test").unwrap();
    assert_eq!(
        storage::insert(&mut out, 1, 7u64, "index"),
        Err(ScheduleStorageError::Capacity("index"))
    );
    assert!(out.is_empty());
    storage::insert(&mut out, 0, 7, "test").unwrap();
    assert_eq!(
        storage::insert(&mut out, 0, 8, "full"),
        Err(ScheduleStorageError::Capacity("full"))
    );
    assert_eq!(out, [7]);
    let plan = fixture::plan(StealingPolicy::None, 1);
    assert_eq!(
        ExactAdmissionStorageQuote::for_plan(&plan, ScheduleEventCount::new(usize::MAX)),
        Err(ScheduleStorageError::Layout)
    );
}

#[test]
fn admitted_exact_copy_preserves_all_authority_and_refuses_allocation_without_mutation() {
    let plan = fixture::plan(StealingPolicy::None, 2);
    let mut issuer = ExactNoteIssuer::new().unwrap();
    for pairs in [0, 1, 32] {
        let input = events(&plan, &mut issuer, pairs);
        let original = AdmittedExactCompiledStream::admit(&plan, &issuer, &input).unwrap();
        let mut copy = None;
        let allocations = crate::tests::render_allocation::count_allocs(|| {
            copy = Some(original.try_copy().unwrap());
        });
        assert_eq!(allocations, u64::from(pairs != 0));
        let copy = copy.unwrap();
        assert_eq!(copy, original);
        assert_eq!(copy.plan(), plan.id());
        assert_eq!(copy.issuer(), issuer.id());
        assert_eq!(
            copy.retained_backing_bytes(),
            original.retained_backing_bytes()
        );
        if pairs != 0 {
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    assert!(matches!(
                        arrays::faults::after(0, || original.try_copy()),
                        Err(ScheduleStorageError::Allocation("exact stream copy"))
                    ));
                }),
                0
            );
            assert_eq!(original.events(), input);
            assert_eq!(original.issuer(), issuer.id());
        }
    }
}
