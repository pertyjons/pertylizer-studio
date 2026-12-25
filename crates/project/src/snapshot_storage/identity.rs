//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(
    EntityOrdinal,
    EntityKind,
    ProjectNamespace,
    AllocationHighWater,
    LogicalNodeIdentity
);
crate::snapshot_storage::fields!(AllocationState {
    namespace,
    high_water
});
