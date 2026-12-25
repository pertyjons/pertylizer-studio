//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(
    Pan,
    BipolarAmount,
    ProjectSeed,
    ProjectColor,
    PreviewOctave,
    CanvasCoordinate,
    ViewZoom
);
