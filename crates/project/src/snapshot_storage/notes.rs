//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(
    ClipTick,
    TickSpan,
    NoteVelocity,
    GlideInterpolation,
    VibratoShape,
    OrnamentSpacing,
    OrnamentDynamics,
    OrnamentPlacement,
    OrnamentHitCount
);
impl HeapBacking for GlideFrom {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Semitones(v0) => v0.heap_backing(),
            Self::Pitch(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(NoteGlide {
    from,
    time,
    interpolation
});
crate::snapshot_storage::fields!(Vibrato {
    depth,
    rate,
    delay,
    shape
});
crate::snapshot_storage::fields!(NoteExpression {
    vibrato,
    accent,
    gate,
    ghost,
    probability
});
crate::snapshot_storage::fields!(Ornament {
    count,
    spacing,
    spacing_curve,
    dynamics,
    placement,
    pitch_offset,
    grace_gate
});
crate::snapshot_storage::fields!(Note {
    id,
    start,
    duration,
    pitch,
    velocity,
    legato,
    glide,
    expression,
    ornament,
    note_graph
});
