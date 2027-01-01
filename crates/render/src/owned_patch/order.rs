//! Which connections read what their source gave one quantum ago.
use super::*;
use perty_project::{
    graph::GraphEdge, identity::EdgeId, script_bindings::ScriptBindingTarget as Target,
};

/// What hears each source in the same quantum.
pub(super) struct SameQuantum<N>(BTreeMap<N, Vec<N>>);

impl<N> Default for SameQuantum<N> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<N: Copy + Ord> SameQuantum<N> {
    fn reaches(&self, from: N, to: N) -> bool {
        let mut found = BTreeSet::from([from]);
        let mut waiting = vec![from];
        while let Some(node) = waiting.pop() {
            if node == to {
                return true;
            }
            for next in self.0.get(&node).into_iter().flatten() {
                if found.insert(*next) {
                    waiting.push(*next);
                }
            }
        }
        false
    }

    /// Adds a connection. One that would close a circle is not added: it reads late.
    pub(super) fn reads_late(&mut self, source: N, target: N) -> bool {
        let late = self.reaches(target, source);
        if !late {
            self.0.entry(source).or_default().push(target);
        }
        late
    }
}

/// The cables that close a circle. They are taken in the order they were drawn, so a new
/// cable never changes when the older ones are heard.
pub(super) fn late_cables(graph: &GraphDefinition, active: &BTreeSet<NodeId>) -> BTreeSet<EdgeId> {
    let mut order = SameQuantum::default();
    // What a Script reads by name cannot wait, so a cable has to.
    for node in &graph.nodes {
        if let NodeDefinition::Script(script) = &node.definition
            && active.contains(&node.id)
        {
            for row in script.bindings().rows() {
                if let Target::Signal { node: source, .. }
                | Target::AudioSignal { node: source, .. } = &row.target
                {
                    let _circle_of_names = order.reads_late(*source, node.id);
                }
            }
        }
    }
    let mut cables: Vec<&GraphEdge> = (graph.edges.iter())
        .filter(|edge| active.contains(&edge.from.node) && active.contains(&edge.to.node))
        .collect();
    cables.sort_unstable_by_key(|edge| edge.id);
    cables
        .into_iter()
        .filter(|edge| order.reads_late(edge.from.node, edge.to.node))
        .map(|edge| edge.id)
        .collect()
}
