use super::*;
#[test]
fn real_reservation_path_checks_layout_allocation_and_actual_grant_before_fill() {
    assert!(matches!(
        reserve::<u64>(usize::MAX, "overflow"),
        Err(NoteGridAnalysisError::StorageLayout)
    ));
    assert_eq!(
        PatternNoteGridStorageQuote::new(None, usize::MAX),
        Err(NoteGridAnalysisError::StorageLayout)
    );
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    let refused = reserve_with::<u64>(2, "injected refusal", |_, _| Err(failure));
    assert_eq!(
        refused,
        Err(NoteGridAnalysisError::StorageAllocation("injected refusal"))
    );
    let oversized = reserve_with::<u64>(2, "injected grant", |buffer, count| {
        buffer.try_reserve_exact(count + 1)
    });
    assert_eq!(
        oversized,
        Err(NoteGridAnalysisError::StorageCapacity("injected grant"))
    );
    let mut accepted = reserve::<u64>(1, "exact").unwrap();
    let measured = allocation_counter::measure(|| {
        push(&mut accepted, 7, "exact").unwrap();
        assert_eq!(
            push(&mut accepted, 8, "exact"),
            Err(NoteGridAnalysisError::StorageCapacity("exact"))
        );
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(accepted, [7]);
    let empty = allocation_counter::measure(|| {
        assert!(reserve::<u64>(0, "empty").unwrap().is_empty());
    });
    assert_eq!(empty.count_total, 0);
    assert!(check_grant(0, 2, 1, "ready heap").is_err());
    assert!(check_grant(1, 1, 1, "nonempty grant").is_err());
}
