//! Typed native editing intents. These are neither wire nor persisted schemas.
use super::*;
use crate::{
    automation::{AbsoluteTarget, AutomationPoint, TargetOwner, TrackLaneTarget},
    document::{
        AllocationMode, ChannelMix, InstrumentCategory, MidiChannelSelection, Oversampling,
        PatchMetadata, ReturnSend, StealingStrategy,
    },
    graph::{EffectChain, GraphDefinition, GraphEndpoint},
    identity::NodeBindingSlotId,
    parameter_reference::ParameterSelector,
    sampling::{KeyRange, UnitValue},
    timeline::{ClipPoint, RelativeTarget},
    tuning::TuningSelection,
    values::{AuthoredCents, GlideTime, PreviewOctave, ProjectColor, VoiceLimit},
};

mod deletion;
pub(super) use deletion::*;
mod vocabulary;
pub use vocabulary::*;

mod automation;
mod instruments;
mod node_slots;
pub(super) use node_slots::{all as all_slots, removed as removed_slots};
mod probes;
mod routing;
pub(super) use routing::require_detector_source;

/// Preview proves only endpoint ownership in this captured document revision.
/// Port descriptors, signal types, cycles and resources remain compile checks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct ConnectionPreview {
    revision: ProjectRevision,
    connection: GraphConnection,
}
impl ConnectionPreview {
    pub const fn revision(&self) -> ProjectRevision {
        self.revision
    }
    pub fn connection(&self) -> &GraphConnection {
        &self.connection
    }
}
impl ApplicationCore {
    pub fn preview_connection(
        &self,
        expected: ExpectedRevision,
        connection: GraphConnection,
    ) -> Result<ConnectionPreview, OperationDiagnostic> {
        self.owner
            .check_expected(expected)
            .map_err(revision_diagnostic)?;
        let snapshot = self.snapshot();
        validate_connection(snapshot.document().data(), &connection)
            .map_err(|error| error.at(DiagnosticPath::Candidate))?;
        Ok(ConnectionPreview {
            revision: snapshot.revision(),
            connection,
        })
    }
}

pub(super) fn graph(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    edit: GraphEdit,
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    match edit {
        GraphEdit::Connect(connection) => {
            // The base check prevents guessing an ID created earlier in an edit.
            validate_connection(base.data(), &connection)?;
            // Preview and actual admission use this exact structural policy.
            validate_connection(candidate, &connection)?;
            let id = batch.allocate()?;
            graph_mut(candidate, connection.graph)?
                .edges
                .push(crate::graph::GraphEdge {
                    id,
                    from: connection.from,
                    to: connection.to,
                });
            created.push(EntityIdentity::of(id));
            touched.insert(EditedEntity::Edge(id));
            touched.insert(EditedEntity::Graph(connection.graph));
        }
        GraphEdit::Disconnect { graph, edge } => {
            require_edge(base.data(), graph, edge)?;
            let selected = graph_mut(candidate, graph)?;
            if !selected.edges.iter().any(|value| value.id == edge) {
                return Err(EditError::Missing(EntityIdentity::of(edge)));
            }
            selected.edges.retain(|value| value.id != edge);
            touched.insert(EditedEntity::Edge(edge));
            touched.insert(EditedEntity::Graph(graph));
        }
        GraphEdit::SetOutput { graph, output } => {
            require_graph(base.data(), graph)?;
            if let Some(endpoint) = &output {
                require_node(base.data(), graph, endpoint.node)?;
                require_node(candidate, graph, endpoint.node)?;
            }
            graph_mut(candidate, graph)?.output = output;
            touched.insert(EditedEntity::Graph(graph));
        }
        GraphEdit::SetEffectOrder { graph, order } => {
            let chain = require_effect_chain(base.data(), graph)?;
            for node in &order {
                if chain.node(*node).is_none() {
                    return Err(EditError::Missing(EntityIdentity::of(*node)));
                }
            }
            set_order(candidate, graph, order)?;
            touched.insert(EditedEntity::Graph(graph));
        }
        GraphEdit::SetEffectBypass {
            graph,
            node,
            bypassed,
        } => {
            let chain = require_effect_chain(base.data(), graph)?;
            if chain.node(node).is_none() {
                return Err(EditError::Missing(EntityIdentity::of(node)));
            }
            let target = effect_chain_mut(candidate, graph)?
                .effect_mut(node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
            target.bypassed = bypassed;
            touched.insert(EditedEntity::Graph(graph));
        }
    }
    Ok(())
}

pub(super) fn validate_connection(
    data: &ProjectCandidate,
    connection: &GraphConnection,
) -> Result<(), EditError> {
    let graph = require_patch_graph(data, connection.graph)?;
    validate_graph_connection(graph, &connection.from, &connection.to)
}
pub(super) fn validate_graph_connection(
    graph: &GraphDefinition,
    from: &GraphEndpoint,
    to: &GraphEndpoint,
) -> Result<(), EditError> {
    for endpoint in [from, to] {
        if !graph.nodes.iter().any(|n| n.id == endpoint.node) {
            return Err(EditError::Missing(EntityIdentity::of(endpoint.node)));
        }
    }
    Ok(())
}
pub(super) fn graph_ref(data: &ProjectCandidate, graph: GraphId) -> Option<&GraphDefinition> {
    data.dsp_patch_graphs().find(|g| g.id == graph)
}
fn require_patch_graph(
    data: &ProjectCandidate,
    graph: GraphId,
) -> Result<&GraphDefinition, EditError> {
    if let Some(found) = graph_ref(data, graph) {
        return Ok(found);
    }
    if data.dsp_effect_chains().any(|(c, _)| c.id == graph) {
        return Err(EditError::Invalid(
            "effect chains do not have cables or an output",
        ));
    }
    Err(EditError::Missing(EntityIdentity::of(graph)))
}
fn require_graph(data: &ProjectCandidate, graph: GraphId) -> Result<&GraphDefinition, EditError> {
    require_patch_graph(data, graph)
}
fn require_effect_chain(
    data: &ProjectCandidate,
    graph: GraphId,
) -> Result<&EffectChain, EditError> {
    if let Some((chain, _)) = data.dsp_effect_chains().find(|(c, _)| c.id == graph) {
        return Ok(chain);
    }
    if data.dsp_patch_graphs().any(|g| g.id == graph) {
        return Err(EditError::Invalid(
            "patch graphs do not have an effect chain",
        ));
    }
    Err(EditError::Missing(EntityIdentity::of(graph)))
}
fn graph_mut(
    data: &mut ProjectCandidate,
    graph: GraphId,
) -> Result<&mut GraphDefinition, EditError> {
    if data.dsp_effect_chains().any(|(c, _)| c.id == graph) {
        return Err(EditError::Invalid(
            "effect chains do not have cables or an output",
        ));
    }
    data.dsp_patch_graphs_mut()
        .find(|g| g.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))
}
pub(super) fn effect_chain_mut(
    data: &mut ProjectCandidate,
    graph: GraphId,
) -> Result<&mut EffectChain, EditError> {
    data.dsp_effect_chains_mut()
        .find(|c| c.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))
}
fn require_node(data: &ProjectCandidate, graph: GraphId, node: NodeId) -> Result<(), EditError> {
    let container = data
        .dsp_containers()
        .find(|c| c.id() == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
    if !container.has_node(node) {
        return Err(EditError::Missing(EntityIdentity::of(node)));
    }
    Ok(())
}
fn require_edge(data: &ProjectCandidate, graph: GraphId, edge: EdgeId) -> Result<(), EditError> {
    if !require_patch_graph(data, graph)?
        .edges
        .iter()
        .any(|e| e.id == edge)
    {
        return Err(EditError::Missing(EntityIdentity::of(edge)));
    }
    Ok(())
}
pub(super) fn set_order(
    data: &mut ProjectCandidate,
    graph: GraphId,
    order: Vec<NodeId>,
) -> Result<(), EditError> {
    let chain = effect_chain_mut(data, graph)?;
    let unique: BTreeSet<_> = order.iter().copied().collect();
    if unique.len() != order.len()
        || order.len() != chain.effects.len()
        || !chain.effects.iter().all(|e| unique.contains(&e.node.id))
    {
        return Err(EditError::Invalid(
            "effect order must name every effect in the chain exactly once",
        ));
    }
    let mut existing = std::mem::take(&mut chain.effects);
    let mut reordered = Vec::with_capacity(order.len());
    for id in order {
        let index = existing
            .iter()
            .position(|e| e.node.id == id)
            .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
        reordered.push(existing.remove(index));
    }
    chain.effects = reordered;
    Ok(())
}

pub(super) fn track(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    edit: TrackEdit,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    routing::track(candidate, base, edit, touched)
}
pub(super) fn routing(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    edit: RoutingEdit,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    routing::apply(candidate, base, edit, touched)
}
pub(super) fn instrument(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    edit: InstrumentEdit,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    instruments::apply(candidate, base, edit, touched)
}
pub(super) fn automation(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    edit: AutomationEdit,
    tracks: &[Option<TrackId>],
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    automation::apply(candidate, base, batch, edit, tracks, created, touched)
}
fn require_track(data: &ProjectCandidate, id: TrackId) -> Result<&Track, EditError> {
    data.tracks
        .iter()
        .find(|t| t.id() == id)
        .ok_or(EditError::Missing(EntityIdentity::of(id)))
}
pub(super) fn require_section(
    data: &ProjectCandidate,
    id: crate::identity::SectionId,
) -> Result<(), EditError> {
    probes::section(data, id)
        .map(|_| ())
        .ok_or(EditError::Missing(EntityIdentity::of(id)))
}
fn track_lanes(track: &Track) -> &[crate::automation::TrackAutomationLane] {
    match track {
        Track::Instrument(t) => &t.automation,
        Track::Automation(t) => &t.automation,
    }
}
pub(super) use probes::{changed, present};

pub(super) fn validate_track_draft(
    base: &ProjectDocument,
    draft: &CreateTrack,
) -> Result<(), EditError> {
    match draft {
        CreateTrack::Instrument {
            instrument, sends, ..
        } => {
            if let Some(id) = instrument {
                routing::require_target(base.data(), &TargetOwner::Instance(*id))?;
            }
            for send in sends {
                routing::require_return(base.data(), send.target)?;
            }
        }
        CreateTrack::Automation { target, .. } => {
            if let Some(target) = target {
                routing::require_target(base.data(), target)?;
            }
        }
    }
    Ok(())
}
