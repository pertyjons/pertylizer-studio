//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(MixParameter, LoopMode, BindingUnavailable);
impl HeapBacking for RelativeTarget {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::ThisTrackPerformanceMix(v0) => v0.heap_backing(),
            Self::ThisTrackPitch => Ok(SnapshotStorageBytes::NONE),
            Self::ThisSourceChannelMix(v0) => v0.heap_backing(),
            Self::ThisSourceInstanceTrim => Ok(SnapshotStorageBytes::NONE),
            Self::ThisSourcePatchTrim => Ok(SnapshotStorageBytes::NONE),
            Self::Node { slot, parameter } => slot.heap_backing()?.add(parameter.heap_backing()?),
            Self::ThisTarget(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(NodeBindingSlot { id, name });
crate::snapshot_storage::fields!(ClipPoint { at, value, curve });
crate::snapshot_storage::fields!(ClipLane { id, target, points });
crate::snapshot_storage::fields!(AutomationClip {
    id,
    name,
    description,
    length,
    node_slots,
    lanes
});
crate::snapshot_storage::fields!(NodeBinding { slot, node });
crate::snapshot_storage::fields!(PatternPlacement {
    id,
    pattern,
    track,
    start,
    length_override,
    loop_mode,
    transpose,
    gain,
    node_bindings
});
crate::snapshot_storage::fields!(AutomationPlacement {
    id,
    clip,
    track,
    start,
    length_override,
    loop_mode,
    node_bindings
});
impl HeapBacking for Placement {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Pattern(v0) => v0.heap_backing(),
            Self::Automation(v0) => v0.heap_backing(),
        }
    }
}
