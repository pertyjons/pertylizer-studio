//! Typed native editing intents. These are neither wire nor persisted schemas.
use super::*;
use crate::{
    automation::{AbsoluteTarget, AutomationPoint, TargetOwner, TrackLaneTarget},
    document::{
        AllocationMode, AudioTap, ChannelMix, InstrumentCategory, MidiChannelSelection,
        Oversampling, PatchMetadata, ReturnSend, StealingStrategy,
    },
    graph::{GraphDefinition, GraphEndpoint},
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
            let original = base
                .data()
                .dsp_graph_captures()
                .find(|g| g.graph().id == graph)
                .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
            if original.processing_order().is_none() {
                return Err(EditError::Invalid(
                    "patch graphs do not have an effect-chain order",
                ));
            }
            for node in &order {
                require_node(base.data(), graph, *node)?;
            }
            set_order(candidate, graph, order)?;
            touched.insert(EditedEntity::Graph(graph));
        }
    }
    Ok(())
}

pub(super) fn validate_connection(
    data: &ProjectCandidate,
    connection: &GraphConnection,
) -> Result<(), EditError> {
    let graph = require_graph(data, connection.graph)?;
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
    data.dsp_graph_captures()
        .find(|g| g.graph().id == graph)
        .map(|g| g.graph())
}
fn require_graph(data: &ProjectCandidate, graph: GraphId) -> Result<&GraphDefinition, EditError> {
    graph_ref(data, graph).ok_or(EditError::Missing(EntityIdentity::of(graph)))
}
fn graph_mut(
    data: &mut ProjectCandidate,
    graph: GraphId,
) -> Result<&mut GraphDefinition, EditError> {
    data.dsp_graphs_mut()
        .find(|g| g.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))
}
fn require_node(data: &ProjectCandidate, graph: GraphId, node: NodeId) -> Result<(), EditError> {
    if !require_graph(data, graph)?
        .nodes
        .iter()
        .any(|n| n.id == node)
    {
        return Err(EditError::Missing(EntityIdentity::of(node)));
    }
    Ok(())
}
fn require_edge(data: &ProjectCandidate, graph: GraphId, edge: EdgeId) -> Result<(), EditError> {
    if !require_graph(data, graph)?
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
    for instrument in &mut data.instruments {
        if instrument.channel.inserts.id == graph {
            instrument.channel.insert_order = order;
            return Ok(());
        }
    }
    if data.master.effects.id == graph {
        data.master.effect_order = order;
        return Ok(());
    }
    for bus in &mut data.returns {
        if bus.effects.id == graph {
            bus.effect_order = order;
            return Ok(());
        }
    }
    Err(EditError::Missing(EntityIdentity::of(graph)))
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
fn track_lanes(track: &Track) -> &[crate::automation::TrackAutomationLane] {
    match track {
        Track::Instrument(t) => &t.automation,
        Track::Automation(t) => &t.automation,
    }
}
pub(super) use probes::{changed, compile_impact, present};

pub(super) fn note_pitch(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    pattern: PatternId,
    note: NoteId,
    pitch: perty_core::MidiNote,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let original = base
        .data()
        .patterns
        .iter()
        .find(|p| p.id == pattern)
        .ok_or(EditError::Missing(EntityIdentity::of(pattern)))?;
    if !original.notes.iter().any(|n| n.id == note) {
        return Err(EditError::Missing(EntityIdentity::of(note)));
    }
    let selected = candidate
        .patterns
        .iter_mut()
        .find(|p| p.id == pattern)
        .ok_or(EditError::Missing(EntityIdentity::of(pattern)))?;
    selected
        .notes
        .iter_mut()
        .find(|n| n.id == note)
        .ok_or(EditError::Missing(EntityIdentity::of(note)))?
        .pitch = pitch;
    touched.insert(EditedEntity::Note(note));
    Ok(())
}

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
