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
pub enum InstrumentTarget {
    Existing(InstrumentId),
    CreatedBy(OperationPosition),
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
    SetOutput {
        graph: GraphTarget,
        output: Option<LocalEndpoint>,
    },
    SetEffectOrder {
        graph: GraphTarget,
        order: Vec<NodeTarget>,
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
pub(super) fn instrument(
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    target: InstrumentTarget,
) -> Result<InstrumentId, EditError> {
    match target {
        InstrumentTarget::Existing(id) => {
            if !base.data().instruments.iter().any(|i| i.id == id) {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            Ok(id)
        }
        InstrumentTarget::CreatedBy(position) => Ok(output(registry, position)?.id),
    }
}
pub(super) fn graph(
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    target: GraphTarget,
) -> Result<GraphId, EditError> {
    match target {
        GraphTarget::Existing(id) => {
            if base.dsp_graph(id).is_none() {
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
            if !base
                .dsp_graph(graph)
                .is_some_and(|g| g.nodes.iter().any(|n| n.id == id))
            {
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
            let selected = candidate
                .dsp_graphs_mut()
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
        LocalGraphEdit::SetOutput {
            graph: target,
            output: endpoint,
        } => {
            let graph = graph(base, registry, target)?;
            let output = endpoint
                .map(|e| {
                    Ok::<_, EditError>(GraphEndpoint {
                        node: node(base, registry, graph, e.node)?,
                        port: e.port,
                    })
                })
                .transpose()?;
            candidate
                .dsp_graphs_mut()
                .find(|g| g.id == graph)
                .ok_or(EditError::Missing(EntityIdentity::of(graph)))?
                .output = output;
            effects.touched.insert(EditedEntity::Graph(graph));
        }
        LocalGraphEdit::SetEffectOrder {
            graph: target,
            order,
        } => {
            let graph = graph(base, registry, target)?;
            let order = order
                .into_iter()
                .map(|n| node(base, registry, graph, n))
                .collect::<Result<Vec<_>, _>>()?;
            edits::set_order(candidate, graph, order)?;
            effects.touched.insert(EditedEntity::Graph(graph));
        }
    }
    Ok(())
}
pub(super) fn bind_track(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    tracks: &[Option<TrackId>],
    track: TrackTarget,
    target: Option<InstrumentTarget>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let track = match track {
        TrackTarget::Existing(id) => {
            if !base.data().tracks.iter().any(|t| t.id() == id) {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            id
        }
        TrackTarget::CreatedBy(position) => tracks
            .get(position.get())
            .copied()
            .flatten()
            .ok_or(EditError::TrackDependency)?,
    };
    let instrument = target.map(|t| instrument(base, registry, t)).transpose()?;
    let target = candidate
        .tracks
        .iter_mut()
        .find(|t| t.id() == track)
        .ok_or(EditError::Missing(EntityIdentity::of(track)))?;
    let Track::Instrument(target) = target else {
        return Err(EditError::Missing(EntityIdentity::of(track)));
    };
    target.instrument = instrument;
    touched.insert(EditedEntity::Track(track));
    Ok(())
}
