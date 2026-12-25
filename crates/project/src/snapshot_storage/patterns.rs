//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(ClipLength);
crate::snapshot_storage::fields!(Pattern {
    id,
    name,
    description,
    length,
    notes,
    note_order,
    node_slots,
    automation,
    note_graph
});
