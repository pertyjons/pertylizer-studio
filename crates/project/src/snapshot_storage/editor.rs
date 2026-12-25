//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(
    CanvasPosition,
    Viewport,
    EditorLayoutVersion,
    EditorLayoutScope,
    EditorRowCount,
    EditorTicksPerRow,
    EditorRowGrid,
    VoiceLaneIndex,
    NoteLaneIntent
);
crate::snapshot_storage::fields!(NodeLayout { node, position });
crate::snapshot_storage::fields!(ExposedPort { label, node, port });
crate::snapshot_storage::fields!(ModuleGroup {
    id,
    name,
    color,
    position,
    collapsed,
    members,
    inputs,
    outputs
});
crate::snapshot_storage::fields!(GraphLayout {
    version,
    id,
    scope,
    nodes,
    groups,
    viewport
});
crate::snapshot_storage::fields!(EditorMetadata {
    focused_instrument,
    layouts,
    row_grid,
    note_lanes
});
