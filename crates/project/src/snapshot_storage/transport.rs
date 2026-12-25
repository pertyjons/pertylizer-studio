//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(
    TempoBpm,
    TempoShape,
    TempoChange,
    Meter,
    MeterChange,
    TransportLoop,
    SectionKind,
    SectionLength,
    TempoSegment
);
crate::snapshot_storage::fields!(Section {
    id,
    name,
    kind,
    start,
    length,
    color
});
crate::snapshot_storage::fields!(Transport {
    default_tempo,
    tempo_changes,
    default_meter,
    meter_changes,
    loop_region,
    sections
});
