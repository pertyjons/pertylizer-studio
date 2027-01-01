//! The live parameters of a module.
use super::*;
use crate::owned_patch::driven;

/// A candidate address alone does not establish an active plan slot.
#[must_use]
pub fn is_live_candidate(def: &NodeDefinition, path: &str) -> bool {
    if let NodeDefinition::Script(script) = def {
        return script
            .parameters()
            .entries()
            .iter()
            .any(|entry| path == format!("/parameters/{}", entry.id.as_u16()));
    }
    driven::is_driven(def, path.trim_start_matches('/'))
}

impl LiveParameterTable {
    pub(super) fn insert_single(
        &mut self,
        target: LiveParameterTarget,
        slot: ParameterSlot,
        unit: ParameterUnit,
    ) {
        self.entries.entry(target).or_insert(LiveEntry {
            slots: vec![slot],
            settings: Vec::new(),
            written: None,
            unit,
        });
    }

    /// Lets a field reach the same parameter of further nodes.
    pub(super) fn extend_slots(
        &mut self,
        plan: &CompiledPlan,
        target: &LiveParameterTarget,
        nodes: &[CoreNode],
        parameter: ParameterId,
    ) {
        if let Some(entry) = self.entries.get_mut(target) {
            let slots = nodes
                .iter()
                .filter_map(|node| plan.resolve_parameter(*node, parameter));
            entry.slots.extend(slots);
        }
    }

    pub(super) fn collect_node(
        &mut self,
        plan: &CompiledPlan,
        authored: &BTreeMap<NodeId, CoreNode>,
        node: &GraphNode,
        copies: &[CoreNode],
    ) {
        let Some(&core_node) = authored.get(&node.id) else {
            return;
        };
        let all = std::iter::once(&core_node).chain(copies);
        let playing: Vec<CoreNode> = all.filter(|node| plan.plays(**node)).copied().collect();
        let fields = (!playing.is_empty()).then(|| driven::fields(&node.definition));
        for (name, parameter, unit) in fields.into_iter().flatten() {
            let target = LiveParameterTarget::node_field(node.id, &format!("/{name}"));
            let entry = LiveEntry {
                slots: Vec::new(),
                settings: playing.iter().map(|node| (*node, parameter)).collect(),
                written: None,
                unit,
            };
            self.entries.insert(target, entry);
        }
        let NodeDefinition::Script(script) = &node.definition else {
            return;
        };
        for entry in script.parameters().entries() {
            let id = entry.id.as_u16();
            let parameter = ParameterId::new(id);
            if let Some(slot) = plan.resolve_parameter(core_node, parameter)
                && let Some(unit) = is_live_eligible(plan, slot)
            {
                let target = LiveParameterTarget::node_field(node.id, &format!("/parameters/{id}"));
                self.insert_single(target.clone(), slot, unit);
                self.extend_slots(plan, &target, copies, parameter);
            }
        }
    }
}
