//! Kind-checked local outputs; positions select captured factory results, never
//! current collection positions or guessed allocation ordinals.
use super::*;
use crate::graph::{GraphEdge, GraphEndpoint};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstrumentGraph {
    Patch,
    Channel,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphTarget {
    Existing(GraphId),
    Instrument {
        operation: OperationPosition,
        graph: InstrumentGraph,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTarget {
    Existing(NodeId),
    AddedBy(OperationPosition),
    Instrument {
        operation: OperationPosition,
        graph: InstrumentGraph,
        node: FactoryNodePosition,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEndpoint {
    pub node: NodeTarget,
    pub port: crate::values::PortKey,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalGraphEdit {
    Connect {
        graph: GraphTarget,
        from: LocalEndpoint,
        to: LocalEndpoint,
    },
}
fn output(
    registry: &factories::FactoryState,
    position: OperationPosition,
) -> Result<&factories::InstrumentOutput, EditError> {
    registry
        .instruments
        .get(position.get())
        .and_then(Option::as_ref)
        .ok_or(EditError::Invalid(
            "instrument dependency must name an earlier instrument factory",
        ))
}
pub(super) fn graph(
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    target: GraphTarget,
) -> Result<GraphId, EditError> {
    match target {
        GraphTarget::Existing(id) => {
            if base.dsp_container(id).is_none() {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            Ok(id)
        }
        GraphTarget::Instrument { operation, graph } => {
            let output = output(registry, operation)?;
            Ok(match graph {
                InstrumentGraph::Patch => output.patch,
                InstrumentGraph::Channel => output.channel,
            })
        }
    }
}
pub(super) fn node(
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    graph: GraphId,
    target: NodeTarget,
) -> Result<NodeId, EditError> {
    let (owner, node) = match target {
        NodeTarget::Existing(id) => {
            if !base.dsp_container(graph).is_some_and(|c| c.has_node(id)) {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            (graph, id)
        }
        NodeTarget::AddedBy(position) => registry
            .nodes
            .get(position.get())
            .copied()
            .flatten()
            .ok_or(EditError::Invalid(
                "node dependency must name an earlier AddNode",
            ))?,
        NodeTarget::Instrument {
            operation,
            graph: role,
            node: position,
        } => {
            let output = output(registry, operation)?;
            let (graph, nodes) = match role {
                InstrumentGraph::Patch => (output.patch, &output.patch_nodes),
                InstrumentGraph::Channel => (output.channel, &output.channel_nodes),
            };
            (
                graph,
                *nodes.get(position.get()).ok_or(EditError::Invalid(
                    "node dependency references an unavailable factory node",
                ))?,
            )
        }
    };
    if owner != graph {
        return Err(EditError::Missing(EntityIdentity::of(node)));
    }
    Ok(node)
}
pub(super) fn script_graph(
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    target: GraphTarget,
) -> Result<GraphId, EditError> {
    if let GraphTarget::Existing(id) = target
        && base.data().mod_grids.iter().any(|g| g.data().id == id)
    {
        return Ok(id);
    }
    graph(base, registry, target)
}

/// A Script that is a module (patch, effect chain, or Mod Grid), or that a row of a Mod Matrix has.
pub(super) fn script(
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    graph: GraphId,
    target: NodeTarget,
) -> Result<NodeId, EditError> {
    match target {
        NodeTarget::Existing(id)
            if (base.dsp_container(graph)).is_some_and(|c| c.script(id).is_some())
                || base
                    .data()
                    .mod_grids
                    .iter()
                    .find(|g| g.data().id == graph)
                    .is_some_and(|g| {
                        g.data().nodes.iter().any(|n| {
                            n.id == id
                                && matches!(
                                    &n.config,
                                    crate::mod_grid::ModGridConfig::Module { definition }
                                        if matches!(definition.as_ref(), NodeDefinition::Script(_))
                                )
                        })
                    }) =>
        {
            Ok(id)
        }
        target => node(base, registry, graph, target),
    }
}
pub(super) fn edit(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    batch: &mut AllocationBatch,
    edit: LocalGraphEdit,
    effects: &mut factories::FactoryEffects<'_>,
) -> Result<(), EditError> {
    match edit {
        LocalGraphEdit::Connect {
            graph: target,
            from,
            to,
        } => {
            let graph = graph(base, registry, target)?;
            let from = GraphEndpoint {
                node: node(base, registry, graph, from.node)?,
                port: from.port,
            };
            let to = GraphEndpoint {
                node: node(base, registry, graph, to.node)?,
                port: to.port,
            };
            if candidate.dsp_effect_chains().any(|(c, _)| c.id == graph) {
                return Err(EditError::Invalid(
                    "effect chains do not have cables or an output",
                ));
            }
            let selected = candidate
                .dsp_patch_graphs_mut()
                .find(|g| g.id == graph)
                .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
            edits::validate_graph_connection(selected, &from, &to)?;
            let id = batch.allocate()?;
            selected.edges.push(GraphEdge { id, from, to });
            effects.created.push(EntityIdentity::of(id));
            effects
                .touched
                .extend([EditedEntity::Graph(graph), EditedEntity::Edge(id)]);
        }
    }
    Ok(())
}
