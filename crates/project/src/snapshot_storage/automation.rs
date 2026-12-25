//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(SongTick, AutomationCurve, CurveStrength);
crate::snapshot_storage::fields!(AutomationPoint { at, value, curve });
impl HeapBacking for TargetOwner {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Track(v0) => v0.heap_backing(),
            Self::Channel(v0) => v0.heap_backing(),
            Self::Instance(v0) => v0.heap_backing(),
            Self::Patch(v0) => v0.heap_backing(),
            Self::Bus(v0) => v0.heap_backing(),
            Self::Node(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(AbsoluteTarget { owner, parameter });
impl HeapBacking for TrackLaneTarget {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Absolute(v0) => v0.heap_backing(),
            Self::ThisTarget(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(TrackAutomationLane { id, target, points });
crate::snapshot_storage::fields!(ProjectAutomationLane { id, target, points });
