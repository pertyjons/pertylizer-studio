//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
impl HeapBacking for ParameterSelector {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Native(v0) => v0.heap_backing(),
            Self::Script(v0) => v0.heap_backing(),
        }
    }
}
