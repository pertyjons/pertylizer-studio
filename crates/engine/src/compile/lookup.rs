//! Primary lowering indices only; nested maps and output arrays are separate owners.
use super::*;
use crate::compile::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
const STORAGE: StorageContext = StorageContext::new(PreparationStage::LoweringLookup);
/// Physical capacities for primary lookup nodes, cables and edge decisions.
/// Compensation counts nonzero edge entries, independently of runtime instances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoweringLookupShape {
    nodes: PreparationEntries,
    edges: PreparationEntries,
    conversions: PreparationEntries,
    compensated_edges: PreparationEntries,
}
impl LoweringLookupShape {
    /// Describe record counts; the quote checks every backing layout and sum.
    pub const fn new(
        nodes: PreparationEntries,
        edges: PreparationEntries,
        conversions: PreparationEntries,
        compensated_edges: PreparationEntries,
    ) -> Self {
        Self {
            nodes,
            edges,
            conversions,
            compensated_edges,
        }
    }
}
/// Conservative requested-heap bounds for the seven primary arrays and sort scratch.
/// Other lowering/IR/output owners and allocator overhead/RSS are separate charges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoweringLookupStorageQuote {
    construction: PreparedBytes,
    live: PreparedBytes,
}
impl LoweringLookupStorageQuote {
    /// Check count-based layouts without allocating or executing musical sources.
    pub fn for_shape(shape: LoweringLookupShape) -> Result<Self, PreparationStorageError> {
        let mut live = PreparedBytes::NONE;
        for term in [
            STORAGE.bytes::<(NodeId, Option<BufferSlot>)>(shape.nodes.get())?,
            STORAGE.bytes::<(NodeId, Option<NodeSlot>)>(shape.nodes.get())?,
            STORAGE.bytes::<(NodeId, Option<crate::plan::PreparedSlot>)>(shape.nodes.get())?,
            STORAGE.bytes::<(crate::ir::EdgeId, FrameCount)>(shape.compensated_edges.get())?,
            STORAGE.bytes::<(crate::ir::EdgeId, crate::validate::Conversion)>(
                shape.conversions.get(),
            )?,
            STORAGE.bytes::<IncomingCable>(shape.edges.get())?,
            STORAGE.bytes::<IncomingGroup>(shape.edges.get())?,
        ] {
            live = STORAGE.add(live, term)?;
        }
        Ok(Self {
            construction: STORAGE.add(live, STORAGE.bytes::<IncomingRow>(shape.edges.get())?)?,
            live,
        })
    }
    /// Read counts from immutable metadata already computed for the same graph.
    /// Callers compose the other preparation phases and their admission separately.
    pub fn for_graph(
        ir: &GraphIr,
        validated: &Validated,
        paths: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        Self::for_shape(LoweringLookupShape::new(
            PreparationEntries::new(ir.nodes().len()),
            PreparationEntries::new(ir.edges().len()),
            PreparationEntries::new(validated.conversions().len()),
            PreparationEntries::new(
                paths
                    .edges()
                    .iter()
                    .filter(|edge| edge.compensation() != FrameCount::ZERO)
                    .count(),
            ),
        ))
    }
    /// Conservative construction bound including live arrays and sort scratch.
    /// These terms need not all coexist at the observed peak.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Backing live during lowering; it is not retained CompiledPlan output.
    pub const fn live_backing_bound(self) -> PreparedBytes {
        self.live
    }
}
// Keys are stable authored IDs. Stored slots retain their own namespaces and
// execution numbering; sorted key position never supplies a slot value.
pub(super) struct NodeBindings<V> {
    rows: Vec<(NodeId, Option<V>)>,
    role: &'static str,
}
impl<V: Copy> NodeBindings<V> {
    fn new(ir: &GraphIr, role: &'static str) -> Result<Self, PreparationStorageError> {
        let mut rows = STORAGE.reserve(ir.nodes().len(), role)?;
        for node in ir.nodes() {
            STORAGE.push(&mut rows, (node.id(), None), role)?;
        }
        rows.sort_unstable_by_key(|(id, _)| *id);
        Ok(Self { rows, role })
    }
    pub(super) fn get(&self, id: &NodeId) -> Option<&V> {
        self.rows
            .binary_search_by_key(id, |(key, _)| *key)
            .ok()
            .and_then(|at| self.rows.get(at))
            .and_then(|(_, value)| value.as_ref())
    }
    pub(super) fn insert(
        &mut self,
        id: NodeId,
        value: V,
    ) -> Result<Option<V>, PreparationStorageError> {
        let at = self
            .rows
            .binary_search_by_key(&id, |(key, _)| *key)
            .map_err(|_| STORAGE.capacity(self.role))?;
        let (_, slot) = self
            .rows
            .get_mut(at)
            .ok_or_else(|| STORAGE.capacity(self.role))?;
        Ok(slot.replace(value))
    }
    pub(super) fn entries(&self) -> impl Iterator<Item = (NodeId, V)> + '_ {
        self.rows
            .iter()
            .filter_map(|(id, value)| value.map(|value| (*id, value)))
    }
    #[cfg(test)]
    pub(super) fn into_entries(self) -> impl Iterator<Item = (NodeId, V)> {
        self.rows
            .into_iter()
            .filter_map(|(id, value)| value.map(|value| (id, value)))
    }
    #[cfg(test)]
    fn bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        STORAGE.bytes::<(NodeId, Option<V>)>(self.rows.capacity())
    }
}
pub(super) struct EdgeBindings<V> {
    rows: Vec<(crate::ir::EdgeId, V)>,
}
impl<V: Copy> EdgeBindings<V> {
    fn new(
        count: usize,
        values: impl Iterator<Item = (crate::ir::EdgeId, V)>,
        role: &'static str,
    ) -> Result<Self, PreparationStorageError> {
        let mut rows = STORAGE.reserve(count, role)?;
        for row in values {
            STORAGE.push(&mut rows, row, role)?;
        }
        rows.sort_unstable_by_key(|(id, _)| *id);
        if rows.len() != count || rows.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(STORAGE.capacity(role));
        }
        Ok(Self { rows })
    }
    pub(super) fn get(&self, id: &crate::ir::EdgeId) -> Option<&V> {
        self.rows
            .binary_search_by_key(id, |(key, _)| *key)
            .ok()
            .and_then(|at| self.rows.get(at))
            .map(|(_, value)| value)
    }
    #[cfg(test)]
    fn bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        STORAGE.bytes::<(crate::ir::EdgeId, V)>(self.rows.capacity())
    }
}
#[derive(Clone, Copy)]
struct IncomingRow {
    target: (NodeId, PortId),
    edge: crate::ir::EdgeId,
    source: NodeId,
    port: PortId,
}
struct IncomingGroup {
    target: (NodeId, PortId),
    start: PreparationEntries,
    end: PreparationEntries,
}
type IncomingCable = (crate::ir::EdgeId, NodeId, PortId);
pub(super) struct Incoming {
    groups: Vec<IncomingGroup>,
    payload: Vec<IncomingCable>,
}
impl Incoming {
    fn new(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        let count = ir.edges().len();
        let mut rows = STORAGE.reserve(count, "incoming sort rows")?;
        for edge in ir.edges() {
            STORAGE.push(
                &mut rows,
                IncomingRow {
                    target: edge.to(),
                    edge: edge.id(),
                    source: edge.from().0,
                    port: edge.from().1,
                },
                "incoming sort rows",
            )?;
        }
        // SOUND-INV-008: summed ports add by source identity then EdgeId, so
        // declaration order cannot change the sum; target order only groups queries.
        rows.sort_unstable_by_key(|row| (row.target, row.source, row.edge));
        let mut groups: Vec<IncomingGroup> = STORAGE.reserve(count, "incoming groups")?;
        let mut payload = STORAGE.reserve(count, "incoming payload")?;
        for row in rows {
            if let Some(group) = groups.last_mut().filter(|group| group.target == row.target) {
                let end =
                    group
                        .end
                        .get()
                        .checked_add(1)
                        .ok_or(PreparationStorageError::Layout {
                            stage: PreparationStage::LoweringLookup,
                        })?;
                group.end = PreparationEntries::new(end);
            } else {
                let start = payload.len();
                let end = start
                    .checked_add(1)
                    .ok_or(PreparationStorageError::Layout {
                        stage: PreparationStage::LoweringLookup,
                    })?;
                STORAGE.push(
                    &mut groups,
                    IncomingGroup {
                        target: row.target,
                        start: PreparationEntries::new(start),
                        end: PreparationEntries::new(end),
                    },
                    "incoming groups",
                )?;
            }
            STORAGE.push(
                &mut payload,
                (row.edge, row.source, row.port),
                "incoming payload",
            )?;
        }
        for group in &groups {
            if payload.get(group.start.get()..group.end.get()).is_none() {
                return Err(STORAGE.capacity("incoming ranges"));
            }
        }
        Ok(Self { groups, payload })
    }
    pub(super) fn get(
        &self,
        target: &(NodeId, PortId),
    ) -> Result<Option<&[IncomingCable]>, PreparationStorageError> {
        let Ok(at) = self
            .groups
            .binary_search_by_key(target, |group| group.target)
        else {
            return Ok(None);
        };
        let group = self
            .groups
            .get(at)
            .ok_or_else(|| STORAGE.capacity("incoming ranges"))?;
        self.payload
            .get(group.start.get()..group.end.get())
            .map(Some)
            .ok_or_else(|| STORAGE.capacity("incoming ranges"))
    }
    #[cfg(test)]
    fn bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        STORAGE.add(
            STORAGE.bytes::<IncomingGroup>(self.groups.capacity())?,
            STORAGE.bytes::<IncomingCable>(self.payload.capacity())?,
        )
    }
}
// Signal buffers, executable state and shared prepared records are separate
// numberings. In particular, output boundaries are not authored state records.
pub(super) struct PrimaryLookups {
    pub(super) compensation: EdgeBindings<FrameCount>,
    pub(super) edges_into: Incoming,
    pub(super) converted: EdgeBindings<crate::validate::Conversion>,
    pub(super) slots: NodeBindings<BufferSlot>,
    pub(super) node_slots: NodeBindings<NodeSlot>,
    pub(super) prepared_slots: NodeBindings<crate::plan::PreparedSlot>,
}
impl PrimaryLookups {
    pub(super) fn new(
        ir: &GraphIr,
        validated: &Validated,
        paths: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        let _quote = LoweringLookupStorageQuote::for_graph(ir, validated, paths)?;
        let compensation = EdgeBindings::new(
            paths
                .edges()
                .iter()
                .filter(|edge| edge.compensation() != FrameCount::ZERO)
                .count(),
            paths
                .edges()
                .iter()
                .filter(|edge| edge.compensation() != FrameCount::ZERO)
                .map(|edge| (edge.edge(), edge.compensation())),
            "compensation index",
        )?;
        let edges_into = Incoming::new(ir)?;
        let converted = EdgeBindings::new(
            validated.conversions().len(),
            validated
                .conversions()
                .iter()
                .map(|row| (row.edge, row.conversion)),
            "conversion index",
        )?;
        Ok(Self {
            compensation,
            edges_into,
            converted,
            slots: NodeBindings::new(ir, "buffer slot index")?,
            node_slots: NodeBindings::new(ir, "state slot index")?,
            prepared_slots: NodeBindings::new(ir, "prepared slot index")?,
        })
    }
    #[cfg(test)]
    pub(super) fn storage_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        let mut bytes = PreparedBytes::NONE;
        for term in [
            self.compensation.bytes()?,
            self.edges_into.bytes()?,
            self.converted.bytes()?,
            self.slots.bytes()?,
            self.node_slots.bytes()?,
            self.prepared_slots.bytes()?,
        ] {
            bytes = STORAGE.add(bytes, term)?;
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
