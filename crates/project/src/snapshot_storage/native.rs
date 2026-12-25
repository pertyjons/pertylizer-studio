//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(MsegSegmentParameter);
crate::snapshot_storage::fields!(MsegFields {
    active_count,
    sustain_segment,
    loop_start,
    loop_end,
    loop_enabled,
    time_scale,
    segments
});
crate::snapshot_storage::tuple!(MsegDefinition);
