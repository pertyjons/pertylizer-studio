//! Reads route slots and finds the audible nodes.
use super::*;

/// The slot and the role of a matrix field, `slots/3/source`.
pub(super) fn slot_field(key: &str) -> Option<(usize, &str)> {
    let mut parts = key.strip_prefix("slots/")?.splitn(2, '/');
    let slot = parts.next()?.parse().ok()?;
    Some((slot, parts.next()?))
}

/// The controls of one slot.
pub(super) struct Slot<'a> {
    pub(super) source: &'a Part,
    pub(super) destination: &'a Part,
    pub(super) amount: &'a Part,
    pub(super) enabled: &'a Part,
}

impl<'a> Slot<'a> {
    pub(super) fn find(parts: &'a [Part], slot: usize) -> Option<Self> {
        let part = |role: &str| {
            let name = format!("slots/{slot}/{role}");
            parts.iter().find(|part| part.name == name)
        };
        Some(Self {
            source: part("source")?,
            destination: part("destination")?,
            amount: part("amount")?,
            enabled: part("enabled")?,
        })
    }

    /// A field's committed native token, or none when the field is not a
    /// choice.
    pub(super) fn token(part: &Part) -> Result<Option<ReadSignal<String>>, Error> {
        match &part.control {
            Control::Choice { choice, .. } => Ok(Some(
                choice
                    .parameter
                    .snapshot()
                    .map(|state| state.base.as_str().to_owned())?,
            )),
            _ => Ok(None),
        }
    }
}

/// The nodes the owned-patch path counts as active: those feeding the
/// graph's output through cables, enabled Mod Matrix routes, or active Script
/// bindings. A graph without an output has none.
pub(super) fn audible(graph: &GraphDefinition) -> Vec<NodeId> {
    let mut active: Vec<NodeId> = graph.output.iter().map(|o| o.node).collect();
    let add = |active: &mut Vec<NodeId>, id: NodeId| {
        if !active.contains(&id) {
            active.push(id);
        }
    };
    loop {
        let before = active.len();
        for edge in &graph.edges {
            if active.contains(&edge.to.node) {
                add(&mut active, edge.from.node);
            }
        }
        for node in &graph.nodes {
            match &node.definition {
                NodeDefinition::ModMatrix(matrix) => {
                    for slot in matrix.slots() {
                        if !slot.enabled {
                            continue;
                        }
                        let Some(destination) = &slot.destination else {
                            continue;
                        };
                        if !active.contains(&destination.node) {
                            continue;
                        }
                        if let Some(hosted) = &slot.script {
                            for target in hosted.definition().bindings().referenced_nodes() {
                                if graph.nodes.iter().any(|n| n.id == target) {
                                    add(&mut active, target);
                                }
                            }
                            continue;
                        }
                        match &slot.source {
                            Some(ModulationSource::Signal { node: id, .. }) => {
                                if graph
                                    .nodes
                                    .iter()
                                    .find(|n| n.id == *id)
                                    .is_some_and(|n| is_control_modulation_source(&n.definition))
                                {
                                    add(&mut active, *id);
                                }
                            }
                            Some(ModulationSource::Parameter { address, .. }) => {
                                if graph.nodes.iter().any(|n| n.id == address.node) {
                                    add(&mut active, address.node);
                                }
                            }
                            Some(ModulationSource::Macro(_)) | None => {}
                        }
                    }
                }
                NodeDefinition::Script(script) if active.contains(&node.id) => {
                    for target in script.bindings().referenced_nodes() {
                        if graph.nodes.iter().any(|n| n.id == target) {
                            add(&mut active, target);
                        }
                    }
                }
                _ => {}
            }
        }
        if active.len() == before {
            return active;
        }
    }
}
