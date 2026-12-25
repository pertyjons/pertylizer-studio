//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(
    TargetRelativeDepth,
    ModModuleSeed,
    ModGridScope,
    ModTransportSource,
    ModGridAudioTap,
    ModCombine,
    ModGridVersion,
    HostedReferenceKind
);
impl HeapBacking for ModGridTarget {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Absolute(v0) => v0.heap_backing(),
            Self::Relative(v0) => v0.heap_backing(),
        }
    }
}
impl HeapBacking for ModGridConfig {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Module { definition, seed } => {
                definition.heap_backing()?.add(seed.heap_backing()?)
            }
            Self::Macro { name, value } => name.heap_backing()?.add(value.heap_backing()?),
            Self::Transport { source } => source.heap_backing(),
            Self::MidiCc {
                version,
                cc,
                channel,
            } => version
                .heap_backing()?
                .add(cc.heap_backing()?)?
                .add(channel.heap_backing()?),
            Self::AudioTap { source } => source.heap_backing(),
            Self::Target {
                target,
                amount,
                combine,
            } => target
                .heap_backing()?
                .add(amount.heap_backing()?)?
                .add(combine.heap_backing()?),
        }
    }
}
crate::snapshot_storage::fields!(ModGridNode {
    id,
    description,
    config
});
crate::snapshot_storage::fields!(ModGridEdge { id, from, to });
crate::snapshot_storage::fields!(ModGridCandidate {
    version,
    id,
    name,
    description,
    color,
    scope,
    assigned_tracks,
    nodes,
    edges
});
crate::snapshot_storage::tuple!(ModGridDefinition);
