//! The live parameters of a module.
use super::*;
use crate::owned_patch::driven::{self, Players};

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
    driven::is_driven_at(def, path)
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

    /// The settings of a module, or of one row of a Mod Matrix, in every node that plays them.
    fn collect_settings(
        &mut self,
        plan: &CompiledPlan,
        node: &GraphNode,
        players: impl IntoIterator<Item = CoreNode>,
        path: impl Fn(&str) -> Option<String>,
    ) {
        let players = players.into_iter();
        let playing: Vec<CoreNode> = players.filter(|player| plan.plays(*player)).collect();
        if playing.is_empty() {
            return;
        }
        for (name, parameter, unit) in driven::fields(&node.definition) {
            let Some(path) = path(name) else {
                continue;
            };
            let target = LiveParameterTarget::node_field(node.id, &path);
            let entry = LiveEntry {
                slots: Vec::new(),
                settings: playing.iter().map(|node| (*node, parameter)).collect(),
                written: None,
                unit,
            };
            self.entries.insert(target, entry);
        }
    }

    pub(super) fn collect_node(
        &mut self,
        plan: &CompiledPlan,
        players: Players<'_>,
        node: &GraphNode,
        copies: &[CoreNode],
    ) {
        if let NodeDefinition::ModMatrix(matrix) = &node.definition {
            for row in matrix.slots().iter().map(|slot| slot.position) {
                self.collect_settings(plan, node, players.at(node.id, Some(row)), |name| {
                    Some(format!("/slots/{}/{name}", row.as_u16()))
                });
            }
        }
        let Some(&core_node) = players.authored.get(&node.id) else {
            return;
        };
        let all = std::iter::once(core_node).chain(copies.iter().copied());
        self.collect_settings(plan, node, all, |name| driven::path(&node.definition, name));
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
