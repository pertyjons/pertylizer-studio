//! Latency workspace and result backing; input graph/programs and later copies are separate.
use super::*;
use crate::quantities::PreparedBytes;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct LatencyStorageShape {
    pub nodes: PreparationEntries,
    pub edges: PreparationEntries,
    pub feedback: PreparationEntries,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LatencyStorageQuote {
    shape: LatencyStorageShape,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl LatencyStorageQuote {
    pub fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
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
        let retained = STORAGE.add(
            STORAGE.add(
                STORAGE.bytes::<NodeId>(shape.feedback.get())?,
                STORAGE.bytes::<PathLatency>(shape.nodes.get())?,
            )?,
            STORAGE.bytes::<EdgeLatency>(shape.edges.get())?,
        )?;
        let mut construction = retained;
        for term in [
            STORAGE.bytes::<(NodeId, usize)>(shape.nodes.get())?,
            STORAGE.bytes::<(usize, &IrEdge)>(shape.edges.get())?,
            STORAGE.bytes::<Option<PathLatency>>(shape.nodes.get())?,
        ] {
            construction = STORAGE.add(construction, term)?;
        }
        Ok(Self {
            shape,
            construction,
            retained,
        })
    }
    pub const fn shape(self) -> LatencyStorageShape {
        self.shape
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
