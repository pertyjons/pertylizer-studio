use super::*;
#[test]
fn material_quote_layout_and_aggregate_overflow_refuse_before_allocation() {
    let mut limits = super::super::material_tests::limits();
    limits.material = NoteMaterialCount::new(usize::MAX);
    assert_eq!(
        NoteMaterialStorageQuote::for_limits(limits),
        Err(NoteTransformError::StorageLayout)
    );
    assert_eq!(
        bytes::<RankedMaterial>(usize::MAX),
        Err(NoteTransformError::StorageLayout)
    );
    assert_eq!(
        NoteMaterialStorageBytes(u64::MAX).add(NoteMaterialStorageBytes(1)),
        Err(NoteTransformError::StorageLayout)
    );
}
