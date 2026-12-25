//! Parent 97448fd7 expansion/send/source counters; names and node-scan adapter only.
use super::*;

pub(crate) fn inserted_records_upper_bound_original(ir: &GraphIr, profile: &HostProfile) -> u64 {
    let widened = profile.capabilities().channel_layout().channels() > 1;
    // Only a **mono** signal reaching a wider output is widened; a stereo source — a mix
    // channel's or a sum's since `P08-S001` — is copied out as it is, and charging it a
    // widening refused a plan whose own report fit its budget.
    let reached_output = ir
        .nodes()
        .iter()
        .filter(|node| matches!(node.kind(), IrNodeKind::Output))
        .any(|output| {
            ir.edges().iter().any(|edge| {
                edge.to().0 == output.id()
                    && ir
                        .node_original(edge.from().0)
                        .and_then(|source| ir.descriptor(source.kind()))
                        .and_then(|descriptor| {
                            descriptor
                                .ports
                                .iter()
                                .find(|port| {
                                    port.id() == edge.from().1
                                        && port.direction()
                                            == crate::validate::PortDirection::Output
                                })
                                .map(|port| port.layout())
                        })
                        .unwrap_or(ChannelLayout::Mono)
                        == ChannelLayout::Mono
            })
        });
    let widening = u64::from(reached_output && widened);
    // `P06-S001`'s voice sum: every voice-scope node whose output feeds a node outside the
    // scope is summed by one copy and `voices − 1` accumulates, when there is more than one
    // voice. An upper bound, like the widening: a node feeding the scope's outside twice is
    // summed once, and the exact figure is the lowering's.
    let voices = u64::from(ir.voice_instances().get());
    // A stealing plan sums even one voice, because the sum step is where the taken voice's
    // fade is applied (ADR-0058).
    let summed = if voices > 1 || ir.declarations().stealing.steals() {
        (voice_sum_sources_original(ir)
            .iter()
            .map(|id| ir.output_count(*id))
            .fold(0_usize, usize::saturating_add) as u64)
            .saturating_mul(voices)
    } else {
        0
    };
    // `SOUND-INV-031` and `SOUND-INV-014`, **exact** rather than bounded, because this count
    // feeds the memory rows preflight can refuse on: an over-estimate would refuse a plan
    // whose admitted report fits its own budget, which an independent read reproduced. Per
    // declared input port: one widening per cable whose layout is narrower than the port's,
    // and, where the port sums, one accumulate per cable after the first — exactly what
    // lowering schedules. Per instance of the consuming node.
    let scopes: HashMap<NodeId, crate::ir::ExecutionScope> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.scope()))
        .collect();
    let kinds: HashMap<NodeId, IrNodeKind> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.kind()))
        .collect();
    // Per target port: cables, cables to widen, and whether the port sums.
    let mut ports: HashMap<(NodeId, PortId), (u64, u64, bool)> = HashMap::new();
    for edge in ir.edges() {
        let (from, from_port) = edge.from();
        let (to, to_port) = edge.to();
        let Some(target) = kinds
            .get(&to)
            .and_then(|kind| ir.descriptor(*kind))
            .and_then(|descriptor| {
                descriptor.ports.iter().find(|port| {
                    port.id() == to_port
                        && port.direction() == crate::validate::PortDirection::Input
                })
            })
        else {
            continue;
        };
        let source_layout = kinds
            .get(&from)
            .and_then(|kind| ir.descriptor(*kind))
            .and_then(|descriptor| {
                descriptor
                    .ports
                    .iter()
                    .find(|port| {
                        port.id() == from_port
                            && port.direction() == crate::validate::PortDirection::Output
                    })
                    .map(|port| port.layout())
            })
            .unwrap_or(ChannelLayout::Mono);
        let entry = ports.entry((to, to_port)).or_insert((0, 0, false));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = entry
            .1
            .saturating_add(u64::from(source_layout != target.layout()));
        entry.2 = target.fan_in() == crate::validate::FanIn::Summed;
    }
    let mut into_inputs = 0_u64;
    for ((to, _), (cables, widened, sums)) in ports {
        let accumulates = if sums { cables.saturating_sub(1) } else { 0 };
        let instances = if scopes.get(&to) == Some(&crate::ir::ExecutionScope::Voice) {
            voices
        } else {
            1
        };
        into_inputs = into_inputs.saturating_add(
            widened
                .saturating_add(accumulates)
                .saturating_mul(instances),
        );
    }
    widening.saturating_add(summed).saturating_add(into_inputs)
}

pub(crate) fn sends_on_the_busiest_channel_original(ir: &GraphIr) -> crate::quantities::SendCount {
    let mut per_scope: HashMap<crate::ir::ExecutionScope, u32> = HashMap::new();
    for node in ir.nodes() {
        if matches!(
            node.kind(),
            IrNodeKind::Send { .. } | IrNodeKind::PostFaderSend { .. }
        ) {
            let count = per_scope.entry(node.scope()).or_insert(0);
            *count = count.saturating_add(1);
        }
    }
    crate::quantities::SendCount::measured(per_scope.values().copied().max().unwrap_or(0))
}

pub(crate) fn voice_sum_sources_original(ir: &GraphIr) -> Vec<NodeId> {
    let scopes: HashMap<NodeId, crate::ir::ExecutionScope> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.scope()))
        .collect();
    let mut sources: Vec<NodeId> = ir
        .edges()
        .iter()
        .filter(|edge| {
            scopes.get(&edge.from().0) == Some(&crate::ir::ExecutionScope::Voice)
                && scopes
                    .get(&edge.to().0)
                    .is_some_and(|scope| *scope != crate::ir::ExecutionScope::Voice)
        })
        .map(|edge| edge.from().0)
        .collect();
    sources.sort_unstable();
    sources.dedup();
    sources
}
