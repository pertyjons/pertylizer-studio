//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(
    SampleFrame,
    SampleFrameLength,
    SampleRegion,
    SampleLoop,
    UnitValue,
    SampleVelocity,
    ZoneGain,
    ZoneFineTune,
    KeyRange,
    VelocityRange,
    SampleDefaults,
    SampleZoneSettings,
    SampleZone,
    ZoneSelection
);
crate::snapshot_storage::fields!(RegionFields { start, end });
crate::snapshot_storage::fields!(KeyRangeFields { low, high });
crate::snapshot_storage::fields!(VelocityFields { low, high });
crate::snapshot_storage::fields!(DefaultsFields {
    root_key,
    crop,
    loop_region
});
impl HeapBacking for SampleOrigin {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Recorded {} => Ok(SnapshotStorageBytes::NONE),
            Self::Imported { path_hint } => path_hint.heap_backing(),
            Self::Generated {} => Ok(SnapshotStorageBytes::NONE),
        }
    }
}
crate::snapshot_storage::fields!(SampleSource {
    origin,
    original_bytes
});
crate::snapshot_storage::fields!(SampleAsset {
    id,
    name,
    description,
    pcm,
    defaults,
    source
});
crate::snapshot_storage::fields!(ZoneSettingsFields {
    keys,
    velocities,
    root_key,
    fine_tune,
    region,
    loop_region,
    gain
});
crate::snapshot_storage::fields!(SampleMap {
    id,
    name,
    selection,
    zones
});
crate::snapshot_storage::fields!(MapFields {
    id,
    name,
    selection,
    zones
});
crate::snapshot_storage::fields!(SamplingData { samples, maps });
crate::snapshot_storage::fields!(SamplingFields { samples, maps });
