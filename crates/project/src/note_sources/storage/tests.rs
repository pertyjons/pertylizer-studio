use super::*;
#[test]
fn source_storage_real_helpers_reject_layout_allocator_and_grant_failures_without_growth() {
    assert_eq!(
        NoteSourceStorageQuote::layout(usize::MAX, 0, 0),
        Err(NoteSourceError::StorageLayout)
    );
    assert_eq!(
        NoteSourceStorageQuote::layout(0, 0, usize::MAX),
        Err(NoteSourceError::StorageLayout)
    );
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        reserve_with::<u64>(2, "injected", |_, _| Err(failure)),
        Err(NoteSourceError::StorageAllocation("injected"))
    );
    assert_eq!(
        reserve_with::<u64>(2, "injected", |buffer, count| buffer
            .try_reserve_exact(count + 1)),
        Err(NoteSourceError::StorageCapacity("injected"))
    );
    let mut buffer = reserve::<u64>(1, "exact").unwrap();
    let counted = allocation_counter::measure(|| {
        push(&mut buffer, 7, "exact").unwrap();
        assert_eq!(
            push(&mut buffer, 8, "exact"),
            Err(NoteSourceError::StorageCapacity("exact"))
        );
    });
    assert_eq!(counted.count_total, 0);
    assert_eq!(buffer, [7]);
}
