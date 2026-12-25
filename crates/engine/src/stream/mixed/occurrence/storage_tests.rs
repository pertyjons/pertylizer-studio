use super::*;
use crate::{
    compile::storage::{PreparationStage, PreparationStorageError, faults},
    stream::mixed::{MixedOneShotArmError, history_tests},
};
fn shape(w: usize, q: usize, b: usize) -> MixedOccurrenceStorageQuote {
    MixedOccurrenceStorageQuote::for_shape(
        MixedIngressQueueCount(w),
        MixedIngressQueueCount(q),
        MixedBendScopeCapacity(b),
    )
    .unwrap()
}
fn actual(
    p: &(
        MixedOccurrenceLedger,
        MixedPedalLedger,
        MixedOccurrenceTable,
    ),
) -> u64 {
    p.0.retained_backing_bytes().unwrap().get()
        + p.1.retained_backing_bytes().unwrap().get()
        + p.2.retained_backing_bytes().unwrap().get()
}
#[test]
fn six_array_quote_is_pure_matches_original_state_and_measured_peak_and_retention() {
    for (w, q, b) in [(0, 0, 0), (1, 1, 32), (11, 7, 64)] {
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| quote = Some(shape(w, q, b))),
            0
        );
        let quote = quote.unwrap();
        let mut result = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            result = Some(quote.prepare().unwrap())
        });
        let result = result.unwrap();
        assert_eq!(measured.count_total, if w == 0 { 0 } else { 6 });
        assert_eq!(measured.bytes_max, quote.construction_backing_bound().get());
        assert_eq!(
            u64::try_from(measured.bytes_current).unwrap(),
            quote.retained_backing_bound().get()
        );
        assert_eq!(actual(&result), quote.retained_backing_bound().get());
        let old = (
            MixedOccurrenceLedger::prepare_original(MixedIngressQueueCount(w)),
            MixedPedalLedger::prepare_original(MixedIngressQueueCount(q)),
            MixedOccurrenceTable::prepare_original(
                MixedIngressQueueCount(w),
                MixedIngressQueueCount(q),
                MixedBendScopeCapacity(b),
            ),
        );
        assert_eq!(format!("{result:?}"), format!("{old:?}"));
    }
}
#[test]
fn every_checked_component_allocation_failure_frees_all_partial_arrays() {
    let quote = shape(11, 7, 64);
    for after in 0..6 {
        let mut result = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            result = Some(faults::after(
                PreparationStage::MixedOccurrence,
                after,
                || quote.prepare(),
            ))
        });
        assert!(matches!(
            result.unwrap(),
            Err(PreparationStorageError::Allocation {
                stage: PreparationStage::MixedOccurrence,
                ..
            })
        ));
        assert_eq!(measured.bytes_current, 0);
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
    }
    assert!(faults::after(PreparationStage::MixedOccurrence, 6, || quote.prepare()).is_ok());
}
#[test]
fn actual_component_fee_tracks_six_independent_capacity_changes() {
    for buffer in 0..6 {
        let mut p = shape(11, 7, 64).prepare().unwrap();
        let before = actual(&p);
        let state = format!("{p:?}");
        let measured = crate::tests::render_allocation::measure_allocations(|| match buffer {
            0 => p.0.cells.try_reserve_exact(1).unwrap(),
            1 => p.0.scopes.try_reserve_exact(1).unwrap(),
            2 => p.1.cells.try_reserve_exact(1).unwrap(),
            3 => p.2.cells.try_reserve_exact(1).unwrap(),
            4 => p.2.pedals.try_reserve_exact(1).unwrap(),
            5 => p.2.bends.try_reserve_exact(1).unwrap(),
            _ => unreachable!(),
        });
        assert_eq!(format!("{p:?}"), state);
        assert!(measured.bytes_current > 0);
        assert_eq!(
            actual(&p) - before,
            u64::try_from(measured.bytes_current).unwrap()
        );
    }
}
#[test]
fn oversized_scope_layout_is_refused_before_allocating_any_component() {
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert!(matches!(
                MixedOccurrenceStorageQuote::for_shape(
                    MixedIngressQueueCount(1),
                    MixedIngressQueueCount(1),
                    MixedBendScopeCapacity(usize::MAX)
                ),
                Err(PreparationStorageError::Layout {
                    stage: PreparationStage::MixedOccurrence
                })
            ));
        }),
        0
    );
}
#[test]
fn real_mixed_arm_returns_unchanged_owner_and_candidate_on_each_component_failure() {
    for compiled_first in [true, false] {
        for after in 0..6 {
            let owner = history_tests::bound_with_events(compiled_first, |note| {
                vec![
                    crate::schedule::PlanEvent::new(
                        crate::time::PlanPosition::ZERO,
                        crate::schedule::CompiledPayload::NoteOn {
                            slot: note,
                            key: crate::quantities::MidiNote::new(60).unwrap(),
                            velocity: crate::quantities::Velocity::FULL,
                        },
                    ),
                    crate::schedule::PlanEvent::new(
                        crate::time::PlanPosition::new(128),
                        crate::schedule::CompiledPayload::NoteOff {
                            slot: note,
                            key: crate::quantities::MidiNote::new(60).unwrap(),
                        },
                    ),
                ]
            });
            let history = owner
                .prepare_history(SampleTime::new(64), crate::time::PlanPosition::new(15))
                .unwrap();
            let candidate = owner
                .stamp_suffix(owner.prepare_suffix(history).unwrap())
                .unwrap();
            let before_owner = format!("{owner:?}");
            let before_candidate = format!("{candidate:?}");
            let refused = faults::after(PreparationStage::MixedOccurrence, after, || {
                owner.arm_one_shot(candidate, &history_tests::mixed_profile())
            })
            .err()
            .unwrap();
            assert!(matches!(
                refused.reason,
                MixedOneShotArmError::Preparation(PreparationStorageError::Allocation {
                    stage: PreparationStage::MixedOccurrence,
                    ..
                })
            ));
            assert_eq!(format!("{:?}", refused.owner), before_owner);
            assert_eq!(format!("{:?}", refused.candidate), before_candidate);
            let (control, audio) = refused
                .owner
                .arm_one_shot(refused.candidate, &history_tests::mixed_profile())
                .unwrap();
            let q = shape(
                audio.occurrences.cells.len(),
                audio.occurrences.pedals.len(),
                audio.occurrences.bends.len(),
            );
            assert_eq!(
                control
                    .occurrence_ledger
                    .retained_backing_bytes()
                    .unwrap()
                    .get()
                    + control.pedal_ledger.retained_backing_bytes().unwrap().get()
                    + audio.occurrences.retained_backing_bytes().unwrap().get(),
                q.retained_backing_bound().get()
            );
        }
    }
}
