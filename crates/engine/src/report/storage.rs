//! One compiler report's path-copy backing. Original/preflight/exact owners are separate.
use crate::{
    compile::storage::{PreparationStage, PreparationStorageError, StorageContext},
    ir::{GraphIr, IrNodeKind, NodeId},
    latency::{EdgeLatency, LatencyStorageShape, PathLatency},
    quantities::PreparedBytes,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ReportStorageQuote {
    backing: PreparedBytes,
}
impl ReportStorageQuote {
    pub fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        use crate::compile::storage::PreparationEntries;
        Self::for_shape(LatencyStorageShape {
            nodes: PreparationEntries::new(ir.nodes().len()),
            edges: PreparationEntries::new(ir.edges().len()),
            feedback: PreparationEntries::new(
                ir.nodes()
                    .iter()
                    .filter(|node| matches!(node.kind(), IrNodeKind::FeedbackDelay))
                    .count(),
            ),
        })
    }
    pub fn for_shape(shape: LatencyStorageShape) -> Result<Self, PreparationStorageError> {
        let storage = StorageContext::new(PreparationStage::Report);
        let backing = storage.add(
            storage.add(
                storage.bytes::<NodeId>(shape.feedback.get())?,
                storage.bytes::<PathLatency>(shape.nodes.get())?,
            )?,
            storage.bytes::<EdgeLatency>(shape.edges.get())?,
        )?;
        Ok(Self { backing })
    }
    /// Heap backing of one copy; fixed report headers are inline and separately owned.
    pub const fn backing_bound(self) -> PreparedBytes {
        self.backing
    }
}
