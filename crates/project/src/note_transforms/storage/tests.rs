use super::*;
#[test]
fn real_fixed_map_reservation_replacement_copy_and_refusal_never_grow() {
    assert!(matches!(
        FixedMap::<u64, u64>::prepare(NotePreparationEntries::new(usize::MAX), "overflow"),
        Err(NoteTransformError::StorageLayout)
    ));
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        reserve_with::<u64>(2, "injected", |_, _| Err(failure)),
        Err(NoteTransformError::StorageAllocation("injected"))
    );
    assert_eq!(
        reserve_with::<u64>(2, "injected", |buffer, count| buffer
            .try_reserve_exact(count + 1)),
        Err(NoteTransformError::StorageCapacity("injected"))
    );
    let mut table = None;
    let counted = allocation_counter::measure(|| {
        table =
            Some(FixedMap::<u64, u64>::prepare(NotePreparationEntries::new(2), "table").unwrap());
    });
    let mut table = table.unwrap();
    assert_eq!(counted.bytes_total, table.backing_bytes().unwrap().as_u64());
    let counted = allocation_counter::measure(|| {
        assert_eq!(table.insert(2, 20).unwrap(), None);
        assert_eq!(table.insert(1, 10).unwrap(), None);
        assert_eq!(table.insert(2, 21).unwrap(), Some(20));
        assert_eq!(
            table.insert(3, 30),
            Err(NoteTransformError::StorageCapacity("table"))
        );
    });
    assert_eq!(counted.count_total, 0);
    assert_eq!(table.keys().copied().collect::<Vec<_>>(), [1, 2]);
    let mut copy = None;
    let counted = allocation_counter::measure(|| {
        copy = Some(table.try_copy().unwrap());
    });
    let copy = copy.unwrap();
    assert_eq!(counted.bytes_total, table.backing_bytes().unwrap().as_u64());
    assert_eq!(copy.entries, table.entries);
    assert_eq!(copy.entries.capacity(), table.entries.capacity());
}
