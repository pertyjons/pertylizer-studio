//! Routing arrays only; the remaining lowerer/renderer/native grant is separate.
use super::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
use super::*;
use crate::ir::{BusTag, ChannelTag, ExecutionScope};
use crate::plan::{BusId, BusRecord, ChannelId, ChannelRecord, PlanId, SendRecord};
const STORAGE: StorageContext = StorageContext::new(PreparationStage::Routing);
type BusStrip = (NodeId, BusTag, [ParameterSlot; 3]);
type SendNode = (NodeId, ExecutionScope, bool, ParameterSlot, ParameterSlot);

/// Authored record counts, distinct from runtime instances and minted identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RoutingShape {
    channels: PreparationEntries,
    buses: PreparationEntries,
    sends: PreparationEntries,
    entries: PreparationEntries,
}
impl RoutingShape {
    /// Describe channel strips, bus strips, send nodes and bus Mix entries.
    pub const fn new(
        channels: PreparationEntries,
        buses: PreparationEntries,
        sends: PreparationEntries,
        entries: PreparationEntries,
    ) -> Self {
        Self {
            channels,
            buses,
            sends,
            entries,
        }
    }
    /// Count borrowed IR metadata only; each count is a subset of the node slice.
    pub fn for_graph(ir: &GraphIr) -> Self {
        Self::new(
            PreparationEntries::new(
                ir.nodes()
                    .iter()
                    .filter(|n| {
                        matches!(n.kind(), IrNodeKind::Channel { .. })
                            && matches!(n.scope(), ExecutionScope::Channel(_))
                    })
                    .count(),
            ),
            PreparationEntries::new(
                ir.nodes()
                    .iter()
                    .filter(|n| {
                        matches!(n.kind(), IrNodeKind::Channel { .. })
                            && matches!(n.scope(), ExecutionScope::Bus(_))
                    })
                    .count(),
            ),
            PreparationEntries::new(
                ir.nodes()
                    .iter()
                    .filter(|n| {
                        matches!(
                            n.kind(),
                            IrNodeKind::Send { .. } | IrNodeKind::PostFaderSend { .. }
                        )
                    })
                    .count(),
            ),
            PreparationEntries::new(
                ir.nodes()
                    .iter()
                    .filter(|n| {
                        matches!(n.kind(), IrNodeKind::Mix)
                            && matches!(n.scope(), ExecutionScope::Bus(_))
                    })
                    .count(),
            ),
        )
    }
}
/// Conservative requested array backing, excluding allocator overhead/RSS and other owners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RoutingStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl RoutingStorageQuote {
    /// Check all eight layouts and their conservative overlap without allocation.
    pub fn for_shape(shape: RoutingShape) -> Result<Self, PreparationStorageError> {
        let retained = STORAGE.add(
            STORAGE.add(
                STORAGE.bytes::<ChannelRecord>(shape.channels.get())?,
                STORAGE.bytes::<BusRecord>(shape.buses.get())?,
            )?,
            STORAGE.bytes::<SendRecord>(shape.sends.get())?,
        )?;
        let mut construction = retained;
        for term in [
            STORAGE.bytes::<BusStrip>(shape.buses.get())?,
            STORAGE.bytes::<SendNode>(shape.sends.get())?,
            STORAGE.bytes::<IndexRow<BusTag, NodeId>>(shape.entries.get())?,
            STORAGE.bytes::<IndexRow<ChannelTag, ChannelId>>(shape.channels.get())?,
            STORAGE.bytes::<IndexRow<BusTag, BusId>>(shape.buses.get())?,
        ] {
            construction = STORAGE.add(construction, term)?;
        }
        Ok(Self {
            construction,
            retained,
        })
    }
    /// Price immutable authored counts, independently of scheduling or DSP execution.
    pub fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        Self::for_shape(RoutingShape::for_graph(ir))
    }
    /// Bound the eight array capacities together; they need not all coexist at peak.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Bound channel/bus/send capacities handed to the compiled plan, including spare rows.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}

// Source iteration rank is a sort tie only, never an authored or minted identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
struct SourceOrder(usize);
struct IndexRow<K, V> {
    key: K,
    value: V,
    order: SourceOrder,
}
struct LastIndex<K, V> {
    rows: Vec<IndexRow<K, V>>,
}
impl<K: Copy + Ord, V: Copy> LastIndex<K, V> {
    fn new(
        count: usize,
        values: impl Iterator<Item = (K, V)>,
        role: &'static str,
    ) -> Result<Self, PreparationStorageError> {
        let mut rows = STORAGE.reserve(count, role)?;
        for (order, (key, value)) in values.enumerate() {
            STORAGE.push(
                &mut rows,
                IndexRow {
                    key,
                    value,
                    order: SourceOrder(order),
                },
                role,
            )?;
        }
        if rows.len() != count {
            return Err(STORAGE.capacity(role));
        }
        rows.sort_unstable_by_key(|row| (row.key, row.order));
        Ok(Self { rows })
    }
    fn get(&self, key: &K) -> Option<&V> {
        let end = self.rows.partition_point(|row| row.key <= *key);
        self.rows
            .get(end.checked_sub(1)?)
            .filter(|row| row.key == *key)
            .map(|row| &row.value)
    }
}

pub(super) struct Pending {
    channels: Vec<ChannelRecord>,
    bus_strips: Vec<BusStrip>,
    send_nodes: Vec<SendNode>,
}
pub(super) struct Output {
    pub(super) channels: Vec<ChannelRecord>,
    pub(super) buses: Vec<BusRecord>,
    pub(super) sends: Vec<SendRecord>,
    pub(super) fault: Option<CompileError>,
}
impl Pending {
    pub(super) fn new(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        Self::for_shape(RoutingShape::for_graph(ir))
    }
    fn for_shape(shape: RoutingShape) -> Result<Self, PreparationStorageError> {
        let _quote = RoutingStorageQuote::for_shape(shape)?;
        Ok(Self {
            channels: STORAGE.reserve(shape.channels.get(), "routing channel records")?,
            bus_strips: STORAGE.reserve(shape.buses.get(), "routing bus strips")?,
            send_nodes: STORAGE.reserve(shape.sends.get(), "routing send nodes")?,
        })
    }
    pub(super) fn channel_count(&self) -> usize {
        self.channels.len()
    }
    pub(super) fn push_channel(
        &mut self,
        record: ChannelRecord,
    ) -> Result<(), PreparationStorageError> {
        STORAGE.push(&mut self.channels, record, "routing channel records")
    }
    pub(super) fn push_bus_strip(
        &mut self,
        record: BusStrip,
    ) -> Result<(), PreparationStorageError> {
        STORAGE.push(&mut self.bus_strips, record, "routing bus strips")
    }
    pub(super) fn push_send(&mut self, record: SendNode) -> Result<(), PreparationStorageError> {
        STORAGE.push(&mut self.send_nodes, record, "routing send nodes")
    }
    pub(super) fn finish(
        self,
        ir: &GraphIr,
        plan_id: PlanId,
    ) -> Result<Output, PreparationStorageError> {
        let Self {
            mut channels,
            mut bus_strips,
            mut send_nodes,
        } = self;
        let mut fault = None;
        // `SOUND-INV-031`: a channel's identity is its position among the plan's channels in
        // ascending node identity — not in schedule order, which is a function of identity too
        // but of the graph's shape besides, so two plans with the same channels in another
        // topology would number them differently.
        channels.sort_unstable_by_key(|record| record.node);
        for (index, record) in channels.iter_mut().enumerate() {
            record.id = crate::plan::ChannelId::new(plan_id, index);
        }
        // `SOUND-INV-034`: a bus's identity is its position among the plan's buses in ascending
        // strip identity, for the reason a channel's is; its entry is the one sum of its scope,
        // which validation held to exactly one. A send's record names whose it is by its scope's
        // tag, where it taps by its kind and scope, and the bus it enters by its one cable's
        // target — every one a fact validation checked, resolved here to the minted identities.
        bus_strips.sort_unstable_by_key(|(strip, _, _)| *strip);
        let entry_count = RoutingShape::for_graph(ir).entries.get();
        let entry_of = LastIndex::new(
            entry_count,
            ir.nodes()
                .iter()
                .filter_map(|node| match (node.kind(), node.scope()) {
                    (IrNodeKind::Mix, ExecutionScope::Bus(tag)) => Some((tag, node.id())),
                    _ => None,
                }),
            "routing bus entry index",
        )?;
        let mut buses = STORAGE.reserve(bus_strips.len(), "routing bus records")?;
        for (index, (strip, tag, [fader, pan, mute])) in bus_strips.iter().copied().enumerate() {
            match entry_of.get(&tag).copied() {
                Some(entry) => STORAGE.push(
                    &mut buses,
                    crate::plan::BusRecord {
                        id: crate::plan::BusId::new(plan_id, index),
                        tag,
                        entry,
                        strip,
                        fader,
                        pan,
                        mute,
                    },
                    "routing bus records",
                )?,
                None => {
                    fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: strip }))
                }
            }
        }
        let channel_by_tag = LastIndex::new(
            channels.len(),
            channels.iter().map(|record| (record.tag, record.id)),
            "routing channel tag index",
        )?;
        let bus_by_tag = LastIndex::new(
            buses.len(),
            buses.iter().map(|record| (record.tag, record.id)),
            "routing bus tag index",
        )?;
        send_nodes.sort_unstable_by_key(|(node, _, _, _, _)| *node);
        let mut sends = STORAGE.reserve(send_nodes.len(), "routing send records")?;
        for (node, scope, post_fader, level, mute) in send_nodes {
            let from = match scope {
                crate::ir::ExecutionScope::Channel(tag) => channel_by_tag
                    .get(&tag)
                    .copied()
                    .map(crate::plan::SendSource::Channel),
                crate::ir::ExecutionScope::Bus(tag) => bus_by_tag
                    .get(&tag)
                    .copied()
                    .map(crate::plan::SendSource::Bus),
                _ => None,
            };
            let into = ir
                .edges()
                .iter()
                .find(|edge| edge.from().0 == node)
                .and_then(|edge| match ir.scope_of(edge.to().0) {
                    Some(crate::ir::ExecutionScope::Bus(tag)) => bus_by_tag.get(&tag).copied(),
                    _ => None,
                });
            let tap = if post_fader || matches!(scope, crate::ir::ExecutionScope::Bus(_)) {
                crate::plan::SendTap::PostFader
            } else {
                crate::plan::SendTap::PreFader
            };
            match (from, into) {
                (Some(from), Some(into)) => STORAGE.push(
                    &mut sends,
                    crate::plan::SendRecord {
                        node,
                        from,
                        tap,
                        into,
                        level,
                        mute,
                    },
                    "routing send records",
                )?,
                _ => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node })),
            }
        }

        Ok(Output {
            channels,
            buses,
            sends,
            fault,
        })
    }
}
#[cfg(test)]
pub(super) mod tests;
