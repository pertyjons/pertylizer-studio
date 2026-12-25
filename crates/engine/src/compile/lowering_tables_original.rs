//! Complete parent105cecbb collection algorithms; enclosing parameter/return wrappers only.
use super::*;
type StateRow = (NodeId, crate::ir::ExecutionScope, NodeSlot);
pub(super) fn order(ir: &GraphIr, validated: &Validated) -> (Vec<NodeId>, usize) {
    let mut order: Vec<NodeId> = validated
        .order()
        .iter()
        .copied()
        .filter(|id| ir.is_modulation_source(*id))
        .collect();
    let sources = order.len();
    order.extend(
        validated
            .order()
            .iter()
            .copied()
            .filter(|id| !ir.is_modulation_source(*id)),
    );
    (order, sources)
}
pub(super) fn tapped(taps: &[crate::plan::TapTarget]) -> Vec<usize> {
    let tapped: Vec<usize> = taps.iter().map(|tap| tap.region.index()).collect();
    tapped
}
pub(super) fn states(
    ir: &GraphIr,
    node_slots: lookup::NodeBindings<NodeSlot>,
) -> (Vec<StateRow>, Vec<StateRow>) {
    let mut authored_state_nodes: Vec<_> = node_slots
        .into_entries()
        .filter_map(|(id, slot)| Some((id, ir.scope_of(id)?, slot)))
        .collect();
    authored_state_nodes.sort_by_key(|(id, _, _)| *id);
    let non_voice_state_nodes = authored_state_nodes
        .iter()
        .copied()
        .filter(|(_, scope, _)| *scope != crate::ir::ExecutionScope::Voice)
        .collect();

    (authored_state_nodes, non_voice_state_nodes)
}
