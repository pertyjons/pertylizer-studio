use super::*;
use crate::{
    host::mixed_targets::storage_controller_plan,
    quantities::NormalizedValue,
    schedule::{
        AdmittedCompiledStream, PlanEvent, ScheduleStorageError,
        exact::{
            AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
        },
        storage as arrays,
    },
};
fn control(plan: CompiledPlan, exact: bool) -> (MixedStreamControl, MixedStreamAudio) {
    let a = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let b = plan.resolve_note(crate::ir::NodeId::new(12)).unwrap_or(a);
    let ka = MidiNote::new(60).unwrap();
    let kb = MidiNote::new(61).unwrap();
    let binding = if exact {
        let mut issuer = ExactNoteIssuer::new().unwrap();
        let first = issuer.issue().unwrap();
        let second = issuer.issue().unwrap();
        let third = issuer.issue().unwrap();
        let events = [
            (
                0,
                ExactCompiledPayload::NoteOn {
                    slot: a,
                    key: ka,
                    velocity: Velocity::FULL,
                    note: first,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            (
                5,
                ExactCompiledPayload::Bend {
                    slot: a,
                    key: ka,
                    cents: Cents::new(12.0).unwrap(),
                    note: first,
                },
            ),
            (
                10,
                ExactCompiledPayload::NoteOn {
                    slot: b,
                    key: kb,
                    velocity: Velocity::FULL,
                    note: second,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            (
                20,
                ExactCompiledPayload::NoteOff {
                    slot: a,
                    key: ka,
                    note: first,
                },
            ),
            (
                25,
                ExactCompiledPayload::Expression {
                    slot: b,
                    key: kb,
                    expression: crate::controller::NoteExpression::Pressure(NormalizedValue::FULL),
                    note: second,
                },
            ),
            (
                30,
                ExactCompiledPayload::NoteOn {
                    slot: a,
                    key: ka,
                    velocity: Velocity::FULL,
                    note: third,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            ),
            (
                40,
                ExactCompiledPayload::NoteOff {
                    slot: b,
                    key: kb,
                    note: second,
                },
            ),
            (
                70,
                ExactCompiledPayload::NoteOff {
                    slot: a,
                    key: ka,
                    note: third,
                },
            ),
        ]
        .into_iter()
        .map(|(at, payload)| ExactPlanEvent::new(PlanPosition::new(at), payload))
        .collect::<Vec<_>>();
        let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
        MixedTargetAdmission::admit_exact(plan, stream, a).unwrap()
    } else {
        let events = [
            (
                0,
                CompiledPayload::NoteOn {
                    slot: a,
                    key: ka,
                    velocity: Velocity::FULL,
                },
            ),
            (
                5,
                CompiledPayload::Bend {
                    slot: a,
                    key: ka,
                    cents: Cents::new(12.0).unwrap(),
                },
            ),
            (
                10,
                CompiledPayload::NoteOn {
                    slot: b,
                    key: kb,
                    velocity: Velocity::FULL,
                },
            ),
            (20, CompiledPayload::NoteOff { slot: a, key: ka }),
            (
                25,
                CompiledPayload::Expression {
                    slot: b,
                    key: kb,
                    expression: crate::controller::NoteExpression::Pressure(NormalizedValue::FULL),
                },
            ),
            (
                30,
                CompiledPayload::NoteOn {
                    slot: a,
                    key: ka,
                    velocity: Velocity::FULL,
                },
            ),
            (40, CompiledPayload::NoteOff { slot: b, key: kb }),
            (70, CompiledPayload::NoteOff { slot: a, key: ka }),
        ]
        .into_iter()
        .map(|(at, payload)| PlanEvent::new(PlanPosition::new(at), payload))
        .collect::<Vec<_>>();
        let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
        MixedTargetAdmission::admit(plan, stream, a).unwrap()
    };
    MixedStreamControl::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
}
fn history(control: &MixedStreamControl) -> MixedHistoryCandidate {
    control
        .prepare_history(SampleTime::new(64), PlanPosition::new(15))
        .unwrap()
}
fn snapshot(h: &MixedHistoryCandidate) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?} {} {:?} {:?} {:?} {:?} {:?}",
        h.plan,
        h.epoch,
        h.table,
        h.requested,
        h.position,
        h.prefix_end,
        h.book,
        h.open_at_destination,
        h.open_count,
        h.restoration,
        h.restoration_count
    )
}
fn suffix_snapshot(s: &MixedSuffixCandidate) -> String {
    format!(
        "{} {:?} {:?} {:?} {:?}",
        snapshot(&s.history),
        s.included,
        s.included_count,
        s.omitted_releases,
        s.omitted_expressions
    )
}
#[test]
fn bounded_history_suffix_and_stamp_match_frozen_scopes_values_indices_and_first_errors() {
    for exact in [false, true] {
        for plan in [
            storage_controller_plan(),
            crate::identity::grouped_plan_for_tests(),
            crate::identity::grouped_mixed_groups_plan(),
        ] {
            let (control, _audio) = control(plan, exact);
            for at in [0, 1, 5, 10, 15, 20, 30, 40, 70, 71] {
                let pos = PlanPosition::new(at);
                let new = control.prepare_history(SampleTime::new(64), pos).unwrap();
                let old = control
                    .prepare_history_original(SampleTime::new(64), pos)
                    .unwrap();
                assert_eq!(snapshot(&new), snapshot(&old));
                for end in [None, Some(PlanPosition::new(40))] {
                    let new = control.prepare_suffix_until(
                        control.prepare_history(SampleTime::new(64), pos).unwrap(),
                        end,
                    );
                    let old = control.prepare_suffix_until_original(
                        control
                            .prepare_history_original(SampleTime::new(64), pos)
                            .unwrap(),
                        end,
                    );
                    match (new, old) {
                        (Ok(a), Ok(b)) => {
                            assert_eq!(suffix_snapshot(&a), suffix_snapshot(&b));
                            let new = control.stamp_events(&a);
                            let old = control.stamp_events_original(&b);
                            match (new, old) {
                                (Ok(a), Ok(b)) => {
                                    assert_eq!(a.events, b.events);
                                    assert_eq!(a.outstanding, b.outstanding);
                                    assert_eq!(a.anchor, b.anchor);
                                    assert_eq!(a.event_count, b.event_count);
                                }
                                (Err(a), Err(b)) => assert_eq!(a, b),
                                _ => panic!("stamp changed"),
                            }
                        }
                        (Err(a), Err(b)) => {
                            assert_eq!(a.0, b.0);
                            assert_eq!(snapshot(&a.1), snapshot(&b.1));
                        }
                        _ => panic!("suffix changed"),
                    }
                }
            }
            let suffix = control.prepare_suffix(history(&control)).unwrap();
            assert_eq!(suffix.included, vec![5, 7]);
            assert_eq!(suffix.omitted_releases, EventCount::measured(2));
            assert_eq!(suffix.omitted_expressions, EventCount::measured(1));
        }
    }
}
#[test]
fn stage_quotes_are_pure_and_cover_physical_peaks_and_all_retained_candidate_arrays() {
    for exact in [false, true] {
        let (control, _audio) = control(crate::identity::grouped_mixed_groups_plan(), exact);
        let mut hquote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| hquote = Some(
                MixedHistoryStorageQuote::for_control(&control, PlanPosition::new(15)).unwrap()
            )),
            0
        );
        let hquote = hquote.unwrap();
        let mut h = None;
        let measured =
            crate::tests::render_allocation::measure_allocations(|| h = Some(history(&control)));
        assert!(measured.bytes_max <= hquote.construction_backing_bound().get());
        let h = h.unwrap();
        assert_eq!(
            u64::try_from(measured.bytes_current).unwrap(),
            hquote.retained_backing_bound().get()
        );
        assert_eq!(
            h.retained_backing_bytes().unwrap(),
            hquote.retained_backing_bound()
        );
        let base = h.retained_backing_bytes().unwrap();
        let mut squote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(
                || squote = Some(MixedSuffixStorageQuote::for_candidate(&control, &h).unwrap())
            ),
            0
        );
        let squote = squote.unwrap();
        let mut suffix = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            suffix = Some(arrays::faults::after(3, || control.prepare_suffix(h)).unwrap())
        });
        assert_eq!(measured.count_total, 3);
        assert!(measured.bytes_max <= squote.construction_backing_bound().get());
        assert_eq!(
            u64::try_from(measured.bytes_current).unwrap(),
            squote.retained_additional_backing_bound().get()
        );
        let suffix = suffix.unwrap();
        assert_eq!(
            suffix.retained_backing_bytes().unwrap().get(),
            base.get() + squote.retained_additional_backing_bound().get()
        );
        let base = suffix.retained_backing_bytes().unwrap();
        let freed = arrays::bytes::<TimedEvent>(suffix.history.restoration.capacity()).unwrap();
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(
                || quote = Some(MixedStampStorageQuote::for_suffix(&control, &suffix).unwrap())
            ),
            0
        );
        let quote = quote.unwrap();
        let mut stamped = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            stamped = Some(
                arrays::faults::after(7, || {
                    control.stamp_suffix(suffix, ActivationSequence::INITIAL)
                })
                .unwrap(),
            )
        });
        assert_eq!(measured.count_total, 7);
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
        assert_eq!(
            i128::from(measured.bytes_current) + i128::from(freed.get()),
            i128::from(quote.retained_new_backing_bound().get())
        );
        let stamped = stamped.unwrap();
        assert_eq!(
            stamped.retained_backing_bytes().unwrap().get(),
            base.get() - freed.get() + quote.retained_new_backing_bound().get()
        );
        assert!(stamped.suffix.history.restoration.is_empty());
        assert_eq!(stamped.suffix.history.restoration_count, EventCount::NONE);
    }
}
#[test]
fn every_history_allocation_failure_leaves_control_unchanged_and_frees_all_new_backing() {
    let (control, _audio) = control(crate::identity::grouped_mixed_groups_plan(), true);
    let before = format!("{control:?}");
    let mut held = None;
    let baseline =
        crate::tests::render_allocation::measure_allocations(|| held = Some(history(&control)));
    drop(held);
    for after in 0..usize::try_from(baseline.count_total).unwrap() {
        let mut result = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            result = Some(arrays::faults::after(after, || {
                control.prepare_history(SampleTime::new(64), PlanPosition::new(15))
            }))
        });
        assert!(matches!(
            result.unwrap(),
            Err(MixedHistoryPrepareError::Storage(
                ScheduleStorageError::Allocation(_)
            ))
        ));
        assert_eq!(measured.bytes_current, 0);
        assert_eq!(format!("{control:?}"), before);
    }
}
#[test]
fn every_suffix_and_stamp_allocation_failure_preserves_consumed_candidate_custody() {
    for exact in [false, true] {
        let (control, _audio) = control(crate::identity::grouped_mixed_groups_plan(), exact);
        for after in 0..3 {
            let h = history(&control);
            let before = snapshot(&h);
            let quote = MixedSuffixStorageQuote::for_candidate(&control, &h).unwrap();
            let mut result = None;
            let measured = crate::tests::render_allocation::measure_allocations(|| {
                result = Some(
                    arrays::faults::after(after, || control.prepare_suffix(h))
                        .err()
                        .unwrap(),
                )
            });
            let (error, h) = *result.unwrap();
            assert!(matches!(
                error,
                MixedSuffixPrepareError::Storage(ScheduleStorageError::Allocation(_))
            ));
            assert_eq!(snapshot(&h), before);
            assert_eq!(
                measured.bytes_current,
                i64::try_from(size_of::<(MixedSuffixPrepareError, MixedHistoryCandidate)>())
                    .unwrap()
            );
            assert!(measured.bytes_max <= quote.construction_backing_bound().get());
            assert!(control.prepare_suffix(h).is_ok());
        }
        for after in 0..7 {
            let suffix = control.prepare_suffix(history(&control)).unwrap();
            let before = suffix_snapshot(&suffix);
            let quote = MixedStampStorageQuote::for_suffix(&control, &suffix).unwrap();
            let mut result = None;
            let measured = crate::tests::render_allocation::measure_allocations(|| {
                result = Some(
                    arrays::faults::after(after, || {
                        control.stamp_suffix(suffix, ActivationSequence::INITIAL)
                    })
                    .err()
                    .unwrap(),
                )
            });
            let (error, suffix) = *result.unwrap();
            assert!(matches!(
                error,
                MixedStampPrepareError::Schedule(SchedulePrepareError::Storage(
                    ScheduleStorageError::Allocation(_)
                ))
            ));
            assert_eq!(suffix_snapshot(&suffix), before);
            assert_eq!(
                measured.bytes_current,
                i64::try_from(size_of::<(MixedStampPrepareError, MixedSuffixCandidate)>()).unwrap()
            );
            assert!(measured.bytes_max <= quote.construction_backing_bound().get());
            assert!(
                control
                    .stamp_suffix(suffix, ActivationSequence::INITIAL)
                    .is_ok()
            );
        }
    }
}

pub(super) fn assert_gate_fee(plan: &CompiledPlan) {
    let mut rows = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        rows = Some(super::super::gate_rows(plan).unwrap());
    });
    let rows = rows.unwrap();
    let actual = size_of::<Vec<usize>>() * rows.capacity()
        + rows
            .iter()
            .map(|row| size_of::<usize>() * row.capacity())
            .sum::<usize>();
    assert_eq!(
        u64::try_from(actual).unwrap(),
        super::super::gate_rows_backing_bound(plan).unwrap().get()
    );
    assert_eq!(
        u64::try_from(measured.bytes_current).unwrap(),
        u64::try_from(actual).unwrap()
    );
}

#[test]
fn pure_gate_price_matches_independently_measured_rows_and_shape_overflows_allocate_nothing() {
    for plan in [
        storage_controller_plan(),
        crate::identity::grouped_plan_for_tests(),
        crate::identity::grouped_mixed_groups_plan(),
    ] {
        assert_gate_fee(&plan);
    }
    let plan = storage_controller_plan();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert_eq!(
                MixedHistoryStorageQuote::for_plan(
                    &plan,
                    crate::schedule::ScheduleEventCount::new(0),
                    HeldNoteCount::measured(0),
                    crate::compile::storage::PreparationEntries::new(usize::MAX)
                ),
                Err(ScheduleStorageError::Layout)
            );
            assert_eq!(
                MixedSuffixStorageQuote::for_shape(
                    crate::schedule::ScheduleEventCount::new(usize::MAX),
                    HeldNoteCount::measured(2),
                    crate::quantities::PreparedBytes::measured(0)
                ),
                Err(ScheduleStorageError::Layout)
            );
            assert_eq!(
                MixedStampStorageQuote::for_shape(
                    crate::schedule::ScheduleEventCount::new(usize::MAX),
                    crate::compile::storage::PreparationEntries::new(1),
                    HeldNoteCount::measured(2)
                ),
                Err(ScheduleStorageError::Layout)
            );
        }),
        0
    );
}

#[test]
fn semantic_suffix_refusal_prices_live_working_arrays_and_returns_original_history() {
    let plan = storage_controller_plan();
    let slot = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let key = MidiNote::new(60).unwrap();
    let events = [
        PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(20),
            CompiledPayload::NoteOff { slot, key },
        ),
        PlanEvent::new(
            PlanPosition::new(30),
            CompiledPayload::NoteOff { slot, key },
        ),
    ];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let binding = MixedTargetAdmission::admit(plan, stream, slot).unwrap();
    let (control, _audio) = MixedStreamControl::open(
        binding,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let history = || {
        control
            .prepare_history(SampleTime::new(64), PlanPosition::new(10))
            .unwrap()
    };
    let h = history();
    let before = snapshot(&h);
    let quote = MixedSuffixStorageQuote::for_candidate(&control, &h).unwrap();
    let mut refused = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        refused = Some(control.prepare_suffix(h).err().unwrap());
    });
    let refused = refused.unwrap();
    let old = control
        .prepare_suffix_until_original(history(), None)
        .err()
        .unwrap();
    assert_eq!(
        refused.0,
        MixedSuffixPrepareError::UnmatchedRelease { event_index: 2 }
    );
    assert_eq!(refused.0, old.0);
    assert_eq!(snapshot(&refused.1), before);
    assert_eq!(snapshot(&refused.1), snapshot(&old.1));
    assert_eq!(measured.count_total, 4);
    assert_eq!(measured.bytes_max, quote.construction_backing_bound().get());
    assert_eq!(
        measured.bytes_current,
        i64::try_from(size_of::<(MixedSuffixPrepareError, MixedHistoryCandidate)>()).unwrap()
    );
}
