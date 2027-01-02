//! Checks a project against the compiler limits before any graph is built.
use super::*;

/// Refuses a project that is too large. Returns the longest stealing fade that any
/// instrument needs.
pub(super) fn check_project(
    input: ProjectBindings<'_>,
    limits: &NativeLimits,
) -> Result<StealingPolicy> {
    check_pcm_upper_bound(input, limits.pcm, limits.pcm_profile)?;
    let data = input.snapshot.document().data();
    let mut stealing = StealingPolicy::None;
    let mut nodes = 0usize;
    let mut edges = 0usize;
    // Each active effect adds the cable that joins it to its chain, plus any external detector cable.
    let mut chain = |effects: &perty_project::graph::EffectChain| {
        let active = effects.active_nodes().count();
        nodes = nodes.saturating_add(active);
        edges = edges.saturating_add(active + effects::detector_edge_count(effects));
    };
    chain(&data.master.effects);
    for bus in &data.returns {
        chain(&bus.effects);
    }
    for binding in input.iter() {
        let instance = binding?.instance;
        let policy = stealing_policy(instance);
        if policy.fade() > stealing.fade() {
            stealing = policy;
        }
        let _edges = effects::source_budget(input.snapshot, instance, limits)?;
        let (graph, inserts) = (&instance.patch.graph, &instance.channel.inserts);
        let active = inserts.active_nodes().count();
        nodes = nodes.saturating_add(graph.nodes.len() + active);
        edges = edges
            .saturating_add(graph.edges.len() + active + effects::detector_edge_count(inserts));
    }
    let grids = mod_grids::size(input.snapshot)?;
    nodes = nodes.saturating_add(grids.nodes);
    edges = edges.saturating_add(grids.edges);
    let nodes = NodeCount::measured(
        u32::try_from(nodes).map_err(|_| Fault::Overflow("project authored nodes"))?,
    );
    if nodes > limits.graph_nodes {
        return Err(Fault::Graph {
            required: nodes,
            limit: limits.graph_nodes,
        });
    }
    let edges = EdgeCount::measured(
        u32::try_from(edges).map_err(|_| Fault::Overflow("project authored edges"))?,
    );
    if edges > limits.graph_edges {
        return Err(Fault::GraphEdges {
            required: edges,
            limit: limits.graph_edges,
        });
    }
    Ok(stealing)
}
