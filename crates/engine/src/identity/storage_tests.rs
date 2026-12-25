use super::*;
use crate::quantities::{HeldNoteCount, PreparedBytes};
fn held(n: u32) -> HeldNoteCount {
    HeldNoteCount::measured(n)
}
fn compare(ranges: &[HeldNoteCount], max: HeldNoteCount, ceiling: u32) {
    match (
        IdentityTable::with_generation_ceiling(max, ranges, ceiling),
        storage_original::table(max, ranges, ceiling),
    ) {
        (Ok(new), Ok(old)) => {
            assert_ne!(new.id, old.id);
            assert_eq!(new.slots, old.slots);
            assert_eq!(new.ranges, old.ranges);
            assert_eq!(
                (new.generation_ceiling, new.retired, new.live, new.minted),
                (old.generation_ceiling, old.retired, old.live, old.minted)
            );
        }
        (Err(new), Err(old)) => assert_eq!(new, old),
        _ => panic!("table constructor changed acceptance"),
    }
    let id = IdentityTable::from_admitted_ranges(&[]).unwrap().id();
    match (
        LiveNotes::for_ranges(id, ranges),
        storage_original::live(id, ranges),
    ) {
        (Ok(new), Ok(old)) => {
            assert_eq!(new.id, old.id);
            assert_eq!(format!("{:?}", new.slots), format!("{:?}", old.slots));
            assert_eq!(new.ranges, old.ranges);
        }
        (Err(new), Err(old)) => assert_eq!(new, old),
        _ => panic!("live constructor changed acceptance"),
    }
}
#[test]
fn fresh_constructor_slots_spans_counters_and_validation_asymmetry_match_parent() {
    for ranges in [
        vec![],
        vec![held(0)],
        vec![held(1), held(0), held(3)],
        vec![held(INDEX_SPACE)],
        vec![held(INDEX_SPACE), held(1)],
        vec![held(0); PRODUCER_SPACE + 1],
    ] {
        for max in [held(0), held(8), held(INDEX_SPACE), held(INDEX_SPACE + 1)] {
            for ceiling in [0, 1, u32::MAX] {
                compare(&ranges, max, ceiling);
            }
        }
    }
    let mut state = 0x7514_3298_u32;
    for case in 0..400 {
        let mut ranges = Vec::new();
        for _ in 0..case % 32 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ranges.push(held(state % 100));
        }
        compare(&ranges, held(INDEX_SPACE), state);
    }
}
#[test]
fn real_reservation_faults_release_prior_arrays_without_reusing_table_ids() {
    for ranges in [
        vec![],
        vec![held(0)],
        vec![held(1)],
        vec![held(0), held(2), held(3)],
    ] {
        let quote = IdentityConstructionStorageQuote::for_ranges(&ranges).unwrap();
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                let _ = IdentityConstructionStorageQuote::for_ranges(&ranges).unwrap();
            }),
            0
        );
        let allocations =
            usize::from(quote.slots().get() > 0) + usize::from(quote.producers().get() > 0);
        let id = IdentityTable::from_admitted_ranges(&[]).unwrap().id();
        for after in 0..allocations {
            let events = crate::tests::render_allocation::count_allocs(|| {
                assert!(matches!(
                    storage::faults::after(after, || IdentityTable::from_admitted_ranges(&ranges)),
                    Err(IdentityError::Storage(IdentityStorageError::Allocation(_)))
                ))
            });
            assert_eq!(events, u64::try_from(after * 2).unwrap());
            let events = crate::tests::render_allocation::count_allocs(|| {
                assert!(matches!(
                    storage::faults::after(after, || LiveNotes::for_ranges(id, &ranges)),
                    Err(IdentityError::Storage(IdentityStorageError::Allocation(_)))
                ))
            });
            assert_eq!(events, u64::try_from(after * 2).unwrap());
        }
    }
    let before = IdentityTable::from_admitted_ranges(&[]).unwrap().id();
    assert!(storage::faults::after(0, || IdentityTable::from_admitted_ranges(&[held(1)])).is_err());
    let after = IdentityTable::from_admitted_ranges(&[]).unwrap().id();
    assert!(after.as_u64() > before.as_u64() + 1);
    let bad = [held(INDEX_SPACE), held(1)];
    assert_eq!(
        storage::faults::after(0, || IdentityTable::from_admitted_ranges(&bad)).unwrap_err(),
        storage_original::table(held(INDEX_SPACE), &bad, u32::MAX).unwrap_err()
    );
    assert_eq!(
        storage::faults::after(0, || LiveNotes::for_ranges(after, &bad)).unwrap_err(),
        storage_original::live(after, &bad).unwrap_err()
    );
}
#[test]
fn actual_identity_array_helpers_refuse_layout_allocator_grant_and_fill_faults() {
    storage::test_reservations();
    assert_eq!(
        storage::bytes::<Slot>(usize::MAX),
        Err(IdentityStorageError::Layout)
    );
    assert_eq!(
        storage::add(
            PreparedBytes::measured(u64::MAX),
            PreparedBytes::measured(1)
        ),
        Err(IdentityStorageError::Layout)
    );
    let mut out = storage::reserve(1, "test").unwrap();
    storage::push(&mut out, 1u64, "test").unwrap();
    assert_eq!(
        storage::push(&mut out, 2, "full"),
        Err(IdentityStorageError::Capacity("full"))
    );
    assert_eq!(out, [1]);
}
