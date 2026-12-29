use super::*;
use crate::quantities::HeldNoteCount;

fn held(n: u32) -> HeldNoteCount {
    HeldNoteCount::measured(n)
}
fn note() -> crate::plan::NoteSlot {
    crate::plan::NoteSlot::new(crate::plan::PlanId::FILL, 0)
}
fn same_table(new: &IdentityTable, old: &IdentityTable) {
    assert_eq!(new.id, old.id);
    assert_eq!(new.slots, old.slots);
    assert_eq!(new.ranges, old.ranges);
    assert_eq!(
        (new.generation_ceiling, new.retired, new.live, new.minted),
        (old.generation_ceiling, old.retired, old.live, old.minted)
    );
}

#[test]
fn working_copies_preserve_complete_parent_state_with_exact_additional_backing() {
    for case in 0..400 {
        let mut source = IdentityTable::with_generation_ceiling(
            held(INDEX_SPACE),
            &[held(case % 19), held(case % 7), held(0)],
            case % 3,
        )
        .unwrap();
        for _ in 0..case % 23 {
            if let Ok(identity) = source.mint(ProducerId::new(0), note())
                && case % 2 == 0
            {
                assert_eq!(source.release(identity), Resolution::Live);
            }
        }
        source.slots.try_reserve_exact(7).unwrap();
        source.ranges.try_reserve_exact(9).unwrap();
        let old = copy_original::copy(&source);
        let before = copy_original::copy(&source);
        let capacities = (source.slots.capacity(), source.ranges.capacity());
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                quote = Some(source.working_copy_backing_bound().unwrap());
            }),
            0
        );
        let mut copied = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                copied = Some(source.working_copy().unwrap());
            }),
            u64::from(!source.slots.is_empty()) + u64::from(!source.ranges.is_empty())
        );
        let copied = copied.unwrap();
        same_table(&copied, &old);
        same_table(&source, &before);
        assert_eq!(
            (source.slots.capacity(), source.ranges.capacity()),
            capacities
        );
        assert_eq!(copied.slots.capacity(), source.slots.len());
        assert_eq!(copied.ranges.capacity(), source.ranges.len());
        assert_eq!(copied.retained_backing_bytes().unwrap(), quote.unwrap());
    }
}

#[test]
fn failed_working_copy_releases_partial_storage_and_preserves_live_obligations() {
    for ranges in [vec![], vec![held(0)], vec![held(2), held(3)]] {
        let mut source = IdentityTable::from_admitted_ranges(&ranges).unwrap();
        let live = source.mint(ProducerId::new(0), note()).ok();
        let before = copy_original::copy(&source);
        let capacities = (source.slots.capacity(), source.ranges.capacity());
        let allocations =
            usize::from(!source.slots.is_empty()) + usize::from(!source.ranges.is_empty());
        for after in 0..allocations {
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    assert!(matches!(
                        storage::faults::after(after, || source.working_copy()),
                        Err(IdentityStorageError::Allocation(_))
                    ));
                }),
                u64::try_from(after * 2).unwrap()
            );
            same_table(&source, &before);
            assert_eq!(
                (source.slots.capacity(), source.ranges.capacity()),
                capacities
            );
            if let Some(identity) = live {
                assert_eq!(source.resolve(identity), Resolution::Live);
            }
        }
        let copy = source.working_copy().unwrap();
        same_table(&copy, &before);
    }
}
