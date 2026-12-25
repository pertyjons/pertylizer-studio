//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(
    InstrumentCategory,
    MidiChannelSelection,
    AllocationMode,
    StealingStrategy,
    Oversampling,
    TapPosition,
    AudioTapOwner,
    AudioTap
);
crate::snapshot_storage::fields!(Author {
    name,
    email,
    website,
    license
});
crate::snapshot_storage::fields!(ProjectMetadata {
    name,
    description,
    song_author,
    author
});
crate::snapshot_storage::fields!(PatchMetadata {
    name,
    version,
    description,
    notes,
    author,
    color,
    tags
});
crate::snapshot_storage::fields!(PerformanceSettings {
    midi_channel,
    key_range,
    transpose,
    max_voices,
    allocation_mode,
    stealing_strategy,
    oversampling,
    unison_detune,
    unison_spread,
    velocity_amp_sensitivity,
    velocity_filter_sensitivity,
    tuning,
    preview_octave,
    glide_override,
    sidechain
});
crate::snapshot_storage::fields!(PatchDefinition {
    id,
    metadata,
    graph,
    output_trim
});
crate::snapshot_storage::fields!(ChannelMix { volume, pan, mute });
crate::snapshot_storage::fields!(ChannelStrip {
    id,
    mix,
    inserts,
    insert_order
});
crate::snapshot_storage::fields!(InstrumentInstance {
    id,
    name,
    description,
    category,
    color,
    performance,
    trim,
    patch,
    channel
});
crate::snapshot_storage::fields!(TrackPerformanceMix { volume, pan, mute });
crate::snapshot_storage::fields!(TrackSendBinding {
    target,
    level,
    pre_fader,
    enabled
});
crate::snapshot_storage::fields!(TrackMetadata {
    name,
    description,
    color
});
crate::snapshot_storage::fields!(InstrumentTrack {
    id,
    metadata,
    instrument,
    mix,
    sends,
    automation
});
crate::snapshot_storage::fields!(AutomationTrack {
    id,
    metadata,
    enabled,
    target,
    automation
});
impl HeapBacking for Track {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Instrument(v0) => v0.heap_backing(),
            Self::Automation(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(ReturnSend {
    target,
    level,
    enabled
});
crate::snapshot_storage::fields!(ReturnBus {
    id,
    metadata,
    mix,
    effects,
    effect_order,
    sends
});
crate::snapshot_storage::fields!(MasterBus {
    id,
    volume,
    effects,
    effect_order
});
crate::snapshot_storage::fields!(ProjectCandidate {
    allocation,
    seed,
    metadata,
    default_glide,
    default_tuning,
    tunings,
    sampling,
    patterns,
    note_graphs,
    mod_grids,
    automation_clips,
    placements,
    transport,
    instruments,
    tracks,
    master,
    returns,
    automation,
    editor
});
crate::snapshot_storage::tuple!(ProjectDocument);
