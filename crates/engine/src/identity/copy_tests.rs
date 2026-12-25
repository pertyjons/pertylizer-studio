use super::*;
use crate::quantities::{HeldNoteCount, MidiNote};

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
fn same_minter(new: &RangeMinter, old: &RangeMinter) {
    assert_eq!(new.id, old.id);
    assert_eq!(new.producer, old.producer);
    assert_eq!(new.span, old.span);
    assert_eq!(new.slots, old.slots);
    assert_eq!(new.slots.capacity(), old.slots.capacity());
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

#[test]
fn successful_split_matches_parent_state_capacities_and_lifecycle() {
    for case in 0..160 {
        let source = IdentityTable::with_generation_ceiling(
            held(INDEX_SPACE),
            &[held(case % 19 + 1), held(case % 11 + 1)],
            case % 3,
        )
        .unwrap();
        let old = copy_original::copy(&source);
        let (new_a, new_b) = source.split_fresh_two().unwrap();
        let (old_a, old_b) = copy_original::split(old).unwrap();
        for (new, old) in [(new_a, old_a), (new_b, old_b)] {
            same_minter(&new, &old);
            let mut new = CompiledRangeMinter::from_partition(new);
            let mut old = CompiledRangeMinter::from_partition(old);
            for _ in 0..50 {
                let new_note = new.mint_keyed(note(), MidiNote::MIN);
                let old_note = old.mint_keyed(note(), MidiNote::MIN);
                assert_eq!(new_note, old_note);
                if let Ok(identity) = new_note {
                    assert_eq!(new.resolve(identity), old.resolve(identity));
                    assert_eq!(new.release(identity), old.release(identity));
                    assert_eq!(new.resolve(identity), old.resolve(identity));
                }
                same_minter(&new.0, &old.0);
            }
        }
    }
}

#[test]
fn split_counts_inherited_capacity_and_returns_original_on_storage_refusal() {
    let mut source = IdentityTable::from_admitted_ranges(&[held(2), held(5)]).unwrap();
    source.slots.try_reserve_exact(23).unwrap();
    source.ranges.try_reserve_exact(11).unwrap();
    let before = copy_original::copy(&source);
    let source_capacity = source.slots.capacity();
    let span_capacity = source.ranges.capacity();
    let source_backing = source.retained_backing_bytes().unwrap();
    let extra = storage::bytes::<Slot>(5).unwrap();
    let peak = storage::add(source_backing, extra).unwrap();
    let retained = storage::add(storage::bytes::<Slot>(source_capacity).unwrap(), extra).unwrap();
    let mut refused = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            refused = Some(storage::faults::after(0, || source.split_fresh_two()).unwrap_err());
        }),
        0
    );
    let (cause, source) = refused.unwrap();
    assert_eq!(
        cause,
        IdentitySplitError::Storage(IdentityStorageError::Allocation("split identity slots"))
    );
    same_table(&source, &before);
    assert_eq!(source.slots.capacity(), source_capacity);
    assert_eq!(source.ranges.capacity(), span_capacity);
    let mut parts = None;
    // One new suffix allocation and destruction of the old span array.
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            parts = Some(source.split_fresh_two().unwrap());
        }),
        2
    );
    let (first, second) = parts.unwrap();
    assert_eq!(first.slots.capacity(), source_capacity);
    assert_eq!(first.slots.len(), 2);
    assert_eq!(second.slots.capacity(), 5);
    let actual_retained = storage::add(
        storage::bytes::<Slot>(first.slots.capacity()).unwrap(),
        storage::bytes::<Slot>(second.slots.capacity()).unwrap(),
    )
    .unwrap();
    assert_eq!(actual_retained, retained);
    assert_eq!(
        storage::add(
            actual_retained,
            storage::bytes::<Range>(span_capacity).unwrap()
        )
        .unwrap(),
        peak
    );
    assert_eq!(first.id, before.id);
    assert_eq!(second.id, before.id);
}

#[test]
fn invalid_split_geometry_and_freshness_match_parent_before_reservation() {
    let base = IdentityTable::from_admitted_ranges(&[held(2), held(3)]).unwrap();
    let mut cases = vec![
        IdentityTable::from_admitted_ranges(&[]).unwrap(),
        IdentityTable::from_admitted_ranges(&[held(0), held(1)]).unwrap(),
        IdentityTable::from_admitted_ranges(&[held(1), held(0)]).unwrap(),
        IdentityTable::from_admitted_ranges(&[held(1), held(1), held(1)]).unwrap(),
    ];
    for change in 0..11 {
        let mut source = copy_original::copy(&base);
        match change {
            0 => source.live = 1,
            1 => source.retired = 1,
            2 => source.minted = 1,
            3 => source.ranges[0].start = 1,
            4 => source.ranges[0].len = u32::MAX,
            5 => source.ranges[1].start = u32::MAX,
            6 => source.ranges[1].len = u32::MAX,
            7 => source.ranges[1].start = 1,
            8 => {
                let _removed = source.slots.pop();
            }
            9 => source.ranges[0].start = u32::MAX,
            _ => source.ranges[1].len = INDEX_SPACE,
        }
        cases.push(source);
    }
    let mut live = copy_original::copy(&base);
    let identity = live.mint(ProducerId::new(0), note()).unwrap();
    cases.push(live);
    let mut retired =
        IdentityTable::with_generation_ceiling(held(5), &[held(2), held(3)], 0).unwrap();
    let retired_identity = retired.mint(ProducerId::new(0), note()).unwrap();
    assert_eq!(retired.release(retired_identity), Resolution::Live);
    cases.push(retired);
    for source in cases {
        let before = copy_original::copy(&source);
        let old = copy_original::split(copy_original::copy(&source)).unwrap_err();
        let mut refused = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                refused = Some(storage::faults::after(0, || source.split_fresh_two()).unwrap_err());
            }),
            0
        );
        let (cause, mut retained) = refused.unwrap();
        assert_eq!(cause, IdentitySplitError::Partition);
        same_table(&retained, &before);
        same_table(&retained, &old);
        if retained.resolve(identity) == Resolution::Live {
            assert_eq!(retained.release(identity), Resolution::Live);
        }
    }
}
