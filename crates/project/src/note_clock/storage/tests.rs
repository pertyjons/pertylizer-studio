use super::*;
#[test]
fn clock_storage_real_reservation_checks_layout_failure_overgrant_and_fill() {
    assert_eq!(
        bytes::<ObservedPoint>(usize::MAX),
        Err(NoteClockError::StorageLayout)
    );
    assert_eq!(
        NoteClockStorageBytes(u64::MAX).add(NoteClockStorageBytes(1)),
        Err(NoteClockError::StorageLayout)
    );
    assert_eq!(
        NoteClockObservationStorageQuote::for_work(NoteTransformWork::new(usize::MAX)),
        Err(NoteClockError::StorageLayout)
    );
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        reserve_with::<u64>(1, "injected", |_, _| Err(failure)),
        Err(NoteClockError::StorageAllocation("injected"))
    );
    assert_eq!(
        reserve_with::<u64>(1, "injected", |out, n| out.try_reserve_exact(n + 1)),
        Err(NoteClockError::StorageCapacity("injected"))
    );
    let mut out = reserve::<u64>(1, "fixed").unwrap();
    let measured = allocation_counter::measure(|| {
        push(&mut out, 7, "fixed").unwrap();
        assert_eq!(
            push(&mut out, 8, "fixed"),
            Err(NoteClockError::StorageCapacity("fixed"))
        );
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(out, [7]);
}
