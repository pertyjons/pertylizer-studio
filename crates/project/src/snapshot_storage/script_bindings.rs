//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(
    ScriptModuleInstance,
    ScriptBindingConstant,
    ScriptParameterRepresentation,
    ScriptAudioLayout,
    ScriptAudioChannel
);
crate::snapshot_storage::fields!(ScriptModuleSelector {
    module,
    instance,
    member
});
crate::snapshot_storage::fields!(SelectorFields {
    module,
    instance,
    member
});
impl HeapBacking for ScriptParameterAddress {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Native { node, parameter } => node.heap_backing()?.add(parameter.heap_backing()?),
            Self::Script { node, parameter } => node.heap_backing()?.add(parameter.heap_backing()?),
        }
    }
}
impl HeapBacking for ScriptBindingTarget {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Signal { node, port } => node.heap_backing()?.add(port.heap_backing()?),
            Self::AudioSignal {
                node,
                port,
                layout,
                channel,
            } => node
                .heap_backing()?
                .add(port.heap_backing()?)?
                .add(layout.heap_backing()?)?
                .add(channel.heap_backing()?),
            Self::Parameter {
                address,
                layer,
                representation,
            } => address
                .heap_backing()?
                .add(layer.heap_backing()?)?
                .add(representation.heap_backing()?),
            Self::Constant(v0) => v0.heap_backing(),
        }
    }
}
crate::snapshot_storage::fields!(ScriptBinding { selector, target });
crate::snapshot_storage::fields!(ScriptBindingTable { rows });
crate::snapshot_storage::fields!(BindingTableFields { rows });
