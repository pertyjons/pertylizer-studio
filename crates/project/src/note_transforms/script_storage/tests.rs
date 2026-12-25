use super::*;
#[test]
fn actual_cache_layout_and_aggregate_overflow_refuse() {
    let refused = allocation_counter::measure(|| {
        assert!(matches!(
            FixedMap::<NodeId, PreparedScript<'_>>::prepare(
                NotePreparationEntries::new(usize::MAX),
                "script cache"
            ),
            Err(NoteTransformError::StorageLayout)
        ));
    });
    assert_eq!(refused.count_total, 0);
    assert_eq!(
        bytes::<NoteScriptDiagnostic>(usize::MAX),
        Err(NoteTransformError::StorageLayout)
    );
    assert_eq!(
        NoteScriptCacheStorageBytes(u64::MAX).add_bytes(1),
        Err(NoteTransformError::StorageLayout)
    );
}
