//! Voice cable transport. Port names, gate semantics and executable
//! connections are separate checks. No execution plan is needed here.

use crate::{
    graph::{GraphDefinition, GraphNode, NodeDefinition},
    identity::NodeId,
    scripts::ScriptDomain,
};
use std::collections::{BTreeMap, BTreeSet};

/// Control sources independent of wiring. A promoted mixer can drive a
/// control cable without becoming an intrinsic Mod Matrix source.
#[must_use]
pub fn is_intrinsic_control_source(def: &NodeDefinition) -> bool {
    matches!(
        def,
        NodeDefinition::Lfo(_)
            | NodeDefinition::Envelope(_)
            | NodeDefinition::Mseg(_)
            | NodeDefinition::KineticModulator(_)
            | NodeDefinition::EnvelopeFollower(_)
            | NodeDefinition::DriftGenerator(_)
            | NodeDefinition::ChaoticOsc(_)
            | NodeDefinition::Euclidean(_)
            | NodeDefinition::RandomGates(_)
            | NodeDefinition::TuringMachine(_)
            | NodeDefinition::BeatDetector(_)
            | NodeDefinition::PitchTracker(_)
    ) || matches!(def, NodeDefinition::Script(script) if script.domain() == ScriptDomain::Control)
}

/// The mixers that carry control signals. Start empty.
pub trait ControlMixers {
    type Error;

    fn contains_control_mixer(&self, id: NodeId) -> bool;
    fn promote(&mut self, id: NodeId) -> Result<(), Self::Error>;

    fn drives_control(&self, node: &GraphNode) -> bool {
        is_intrinsic_control_source(&node.definition) || self.contains_control_mixer(node.id)
    }
}

/// Provide the selected nodes and their incoming sources in that selection.
/// A mixer carries control when a control source reaches it and no audio does,
/// also through a circle of cables. A missing source counts as audio.
pub fn resolve_control_mixers<'a, S: ControlMixers, I: Iterator<Item = Option<&'a GraphNode>>>(
    nodes: impl Iterator<Item = &'a GraphNode>,
    incoming: impl Fn(NodeId) -> I,
    state: &mut S,
) -> Result<(), S::Error> {
    let is_mixer = |node: &GraphNode| matches!(node.definition, NodeDefinition::Mixer(_));
    let mut undecided: Vec<_> = nodes.filter(|node| is_mixer(node)).collect();
    let mut audio = BTreeSet::new();
    loop {
        let before = audio.len();
        for mixer in &undecided {
            let carries_audio = |source: Option<&GraphNode>| {
                source.is_none_or(|source| match is_mixer(source) {
                    true => audio.contains(&source.id),
                    false => !is_intrinsic_control_source(&source.definition),
                })
            };
            let mut sources = incoming(mixer.id).peekable();
            if sources.peek().is_none() || sources.any(carries_audio) {
                audio.insert(mixer.id);
            }
        }
        if audio.len() == before {
            break;
        }
    }
    undecided.retain(|mixer| !audio.contains(&mixer.id));
    loop {
        let before = undecided.len();
        let mut waiting = Vec::new();
        for mixer in undecided {
            if (incoming(mixer.id).flatten()).any(|source| state.drives_control(source)) {
                state.promote(mixer.id)?;
            } else {
                waiting.push(mixer);
            }
        }
        undecided = waiting;
        if undecided.len() == before {
            return Ok(());
        }
    }
}

impl ControlMixers for BTreeSet<NodeId> {
    type Error = std::convert::Infallible;

    fn contains_control_mixer(&self, id: NodeId) -> bool {
        self.contains(&id)
    }

    fn promote(&mut self, id: NodeId) -> Result<(), Self::Error> {
        self.insert(id);
        Ok(())
    }
}

/// Include disconnected islands for editing. Absence does not prove that
/// a mixer is valid audio: it may be empty, mixed or incomplete.
#[must_use]
pub fn control_mixers(graph: &GraphDefinition) -> BTreeSet<NodeId> {
    resolve_graph(graph, None)
}

/// Resolve a proposed edge without allocating a persistent identity or
/// mutating the document. The caller checks endpoints and graph ownership.
#[must_use]
pub fn control_mixers_with_edge(
    graph: &GraphDefinition,
    from: NodeId,
    to: NodeId,
) -> BTreeSet<NodeId> {
    resolve_graph(graph, Some((from, to)))
}

fn resolve_graph(graph: &GraphDefinition, candidate: Option<(NodeId, NodeId)>) -> BTreeSet<NodeId> {
    if !graph
        .nodes
        .iter()
        .any(|node| matches!(node.definition, NodeDefinition::Mixer(_)))
    {
        return BTreeSet::new();
    }
    let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|node| (node.id, node)).collect();
    let mut inputs = BTreeMap::<_, Vec<_>>::new();
    for edge in &graph.edges {
        inputs
            .entry(edge.to.node)
            .or_default()
            .push(nodes.get(&edge.from.node).copied());
    }
    if let Some((from, to)) = candidate {
        inputs
            .entry(to)
            .or_default()
            .push(nodes.get(&from).copied());
    }
    let mut mixers = BTreeSet::new();
    let Ok(()) = resolve_control_mixers(
        graph.nodes.iter(),
        |id| inputs.get(&id).into_iter().flatten().copied(),
        &mut mixers,
    );
    mixers
}
