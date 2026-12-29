//! Channel, bus and send records, whose identities are minted once every strip is known.
use super::*;
use crate::ir::{BusTag, ChannelTag, ExecutionScope};
use crate::plan::{BusId, BusRecord, ChannelId, ChannelRecord, PlanId, SendRecord};
use std::collections::BTreeMap;
type BusStrip = (NodeId, BusTag, [ParameterSlot; 3]);
type SendNode = (NodeId, ExecutionScope, bool, ParameterSlot, ParameterSlot);

#[derive(Default)]
pub(super) struct Pending {
    pub(super) channels: Vec<ChannelRecord>,
    pub(super) bus_strips: Vec<BusStrip>,
    pub(super) send_nodes: Vec<SendNode>,
}
pub(super) struct Output {
    pub(super) channels: Vec<ChannelRecord>,
    pub(super) buses: Vec<BusRecord>,
    pub(super) sends: Vec<SendRecord>,
    pub(super) fault: Option<CompileError>,
}
impl Pending {
    pub(super) fn finish(self, ir: &GraphIr, plan_id: PlanId) -> Output {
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
        let entry_of: BTreeMap<BusTag, NodeId> = ir
            .nodes()
            .iter()
            .filter_map(|node| match (node.kind(), node.scope()) {
                (IrNodeKind::Mix, ExecutionScope::Bus(tag)) => Some((tag, node.id())),
                _ => None,
            })
            .collect();
        let mut buses = Vec::new();
        for (index, (strip, tag, [fader, pan, mute])) in bus_strips.iter().copied().enumerate() {
            match entry_of.get(&tag).copied() {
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
        let channel_by_tag: BTreeMap<ChannelTag, ChannelId> = channels
            .iter()
            .map(|record| (record.tag, record.id))
            .collect();
        let bus_by_tag: BTreeMap<BusTag, BusId> =
            buses.iter().map(|record| (record.tag, record.id)).collect();
        send_nodes.sort_unstable_by_key(|(node, _, _, _, _)| *node);
        let mut sends = Vec::new();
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

        Output {
            channels,
            buses,
            sends,
            fault,
        }
    }
}
