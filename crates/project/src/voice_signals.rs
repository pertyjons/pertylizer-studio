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
            | NodeDefinition::SlewLimiter(_)
            | NodeDefinition::SampleHold(_)
            | NodeDefinition::ClockDivider(_)
            | NodeDefinition::Attenuverter(_)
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
    let mut mixers: BTreeSet<_> = nodes
        .filter(|node| matches!(node.definition, NodeDefinition::Mixer(_)))
        .map(|node| node.id)
        .collect();
    let hears_audio = |mixers: &BTreeSet<NodeId>, id| {
        let is_audio = |source: &GraphNode| {
            !mixers.contains(&source.id) && !is_intrinsic_control_source(&source.definition)
        };
        let mut sources = incoming(id).peekable();
        sources.peek().is_none() || sources.any(|source| source.is_none_or(is_audio))
    };
    while let Some(id) = (mixers.iter().copied()).find(|id| hears_audio(&mixers, *id)) {
        mixers.remove(&id);
    }
    let hears_control = |state: &S, id| {
        let mut sources = incoming(id).flatten();
        sources.any(|source| state.drives_control(source))
    };
    while let Some(id) = (mixers.iter().copied()).find(|id| hears_control(state, *id)) {
        mixers.remove(&id);
        state.promote(id)?;
    }
    Ok(())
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
