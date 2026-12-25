//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
use crate::snapshot_storage::{HeapBacking, SnapshotStorageBytes, SnapshotStorageError};
crate::snapshot_storage::scalar!(
    ModMatrixPosition,
    ModMatrixParameter,
    ModulationParameterLayer
);
crate::snapshot_storage::fields!(ModulationParameter { node, parameter });
impl HeapBacking for ModulationSource {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::Macro(v0) => v0.heap_backing(),
            Self::Signal { node, port } => node.heap_backing()?.add(port.heap_backing()?),
            Self::Parameter { address, layer } => {
                address.heap_backing()?.add(layer.heap_backing()?)
            }
        }
    }
}
crate::snapshot_storage::fields!(ControlScriptNode {
    id,
    description,
    definition
});
crate::snapshot_storage::fields!(ControlScriptFields {
    id,
    description,
    definition
});
crate::snapshot_storage::fields!(ModMatrixSlot {
    position,
    source,
    destination,
    amount,
    enabled,
    script
});
crate::snapshot_storage::fields!(ModMatrixDefinition { grid_size, slots });
crate::snapshot_storage::fields!(ModMatrixFields { grid_size, slots });
