use super::*;
use crate::quantities::{HeldNoteCount, PreparedBytes};
fn held(n: u32) -> HeldNoteCount {
    HeldNoteCount::measured(n)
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
