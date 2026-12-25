//! Complete parent96642481 routing block; owned-input and output-tuple adapters only.
use super::*;
pub(super) struct Pending {
    pub(super) channels: Vec<crate::plan::ChannelRecord>,
    pub(super) bus_strips: Vec<(NodeId, crate::ir::BusTag, [ParameterSlot; 3])>,
    pub(super) send_nodes: Vec<(
        NodeId,
        crate::ir::ExecutionScope,
        bool,
        ParameterSlot,
        ParameterSlot,
    )>,
}
impl Pending {
    pub(super) fn finish(
        self,
        ir: &GraphIr,
        plan_id: crate::plan::PlanId,
        prior: Option<CompileError>,
    ) -> (
        Vec<crate::plan::ChannelRecord>,
        Vec<crate::plan::BusRecord>,
        Vec<crate::plan::SendRecord>,
        Option<CompileError>,
    ) {
        let Self {
            mut channels,
            mut bus_strips,
            mut send_nodes,
        } = self;
        let mut fault = prior;
        // `SOUND-INV-031`: a channel's identity is its position among the plan's channels in
        // ascending node identity — not in schedule order, which is a function of identity too
        // but of the graph's shape besides, so two plans with the same channels in another
        // topology would number them differently.
        channels.sort_by_key(|record| record.node);
        for (index, record) in channels.iter_mut().enumerate() {
            record.id = crate::plan::ChannelId::new(plan_id, index);
        }
        // `SOUND-INV-034`: a bus's identity is its position among the plan's buses in ascending
        // strip identity, for the reason a channel's is; its entry is the one sum of its scope,
        // which validation held to exactly one. A send's record names whose it is by its scope's
        // tag, where it taps by its kind and scope, and the bus it enters by its one cable's
        // target — every one a fact validation checked, resolved here to the minted identities.
        bus_strips.sort_by_key(|(strip, _, _)| *strip);
        let entry_of: HashMap<crate::ir::ExecutionScope, NodeId> = ir
            .nodes()
            .iter()
            .filter(|node| {
                matches!(node.kind(), IrNodeKind::Mix)
                    && matches!(node.scope(), crate::ir::ExecutionScope::Bus(_))
            })
            .map(|node| (node.scope(), node.id()))
            .collect();
        let mut buses: Vec<crate::plan::BusRecord> = Vec::with_capacity(bus_strips.len());
        for (index, (strip, tag, [fader, pan, mute])) in bus_strips.iter().copied().enumerate() {
            match entry_of.get(&crate::ir::ExecutionScope::Bus(tag)).copied() {
                Some(entry) => buses.push(crate::plan::BusRecord {
                    id: crate::plan::BusId::new(plan_id, index),
                    tag,
                    entry,
                    strip,
                    fader,
                    pan,
                    mute,
                }),
                None => {
                    fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: strip }))
                }
            }
        }
        let channel_by_tag: HashMap<crate::ir::ChannelTag, crate::plan::ChannelId> = channels
            .iter()
            .map(|record| (record.tag, record.id))
            .collect();
        let bus_by_tag: HashMap<crate::ir::BusTag, crate::plan::BusId> =
            buses.iter().map(|record| (record.tag, record.id)).collect();
        send_nodes.sort_by_key(|(node, _, _, _, _)| *node);
        let mut sends: Vec<crate::plan::SendRecord> = Vec::with_capacity(send_nodes.len());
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
                (Some(from), Some(into)) => sends.push(crate::plan::SendRecord {
                    node,
                    from,
                    tap,
                    into,
                    level,
                    mute,
                }),
                _ => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node })),
            }
        }

        (channels, buses, sends, fault)
    }
}
