use super::*;
#[test]
fn partition_layout_and_aggregate_overflow_are_explicit() {
    assert_eq!(
        bytes::<PartitionEntry>(usize::MAX),
        Err(NoteTransformError::StorageLayout)
    );
    assert_eq!(
        NotePartitionStorageBytes(u64::MAX).add(NotePartitionStorageBytes(1)),
        Err(NoteTransformError::StorageLayout)
    );
}
