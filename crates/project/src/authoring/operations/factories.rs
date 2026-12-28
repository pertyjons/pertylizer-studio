//! Typed authoring factories. Local positions select newly minted records only.
use super::*;
use crate::{
    document::{
        ChannelMix, ChannelStrip, InstrumentCategory, InstrumentInstance, PatchDefinition,
        PatchMetadata, PerformanceSettings,
    },
    graph::{GraphDefinition, GraphEdge, GraphEndpoint, GraphNode},
    notes::{ClipTick, Note, NoteExpression, NoteGlide, NoteVelocity, Ornament},
    patterns::{ClipLength, Pattern},
    script_bindings::ScriptBindingTable,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDefinition, ScriptDomain, ScriptSourceText},
    values::{ParameterKey, PortKey, ProjectColor},
};

mod drafts;
pub use drafts::*;
mod scripts;
pub(super) use scripts::*;

pub(super) struct InstrumentOutput {
    pub id: InstrumentId,
    pub patch: GraphId,
    pub channel: GraphId,
    pub patch_nodes: Vec<NodeId>,
    pub channel_nodes: Vec<NodeId>,
}
impl InstrumentOutput {
    pub fn capture(instrument: &InstrumentInstance) -> Self {
        Self {
            id: instrument.id,
            patch: instrument.patch.graph.id,
            channel: instrument.channel.inserts.id,
            patch_nodes: instrument.patch.graph.nodes.iter().map(|n| n.id).collect(),
            channel_nodes: instrument
                .channel
                .inserts
                .nodes
                .iter()
                .map(|n| n.id)
                .collect(),
        }
    }
}
pub(super) struct FactoryState {
    patterns: Vec<Option<PatternId>>,
    pending_pattern: Option<PatternId>,
    pub(super) instruments: Vec<Option<InstrumentOutput>>,
    pub(super) pending_instrument: Option<InstrumentOutput>,
    pub(super) nodes: Vec<Option<(GraphId, NodeId)>>,
    pub(super) pending_node: Option<(GraphId, NodeId)>,
}
impl FactoryState {
    pub fn new() -> Self {
        Self {
            patterns: vec![],
            pending_pattern: None,
            instruments: vec![],
            pending_instrument: None,
            nodes: vec![],
            pending_node: None,
        }
    }
    pub fn finish_step(&mut self) {
        self.patterns.push(self.pending_pattern.take());
        self.instruments.push(self.pending_instrument.take());
        self.nodes.push(self.pending_node.take());
    }
    pub fn pattern(
        &self,
        base: &ProjectDocument,
        target: PatternTarget,
    ) -> Result<PatternId, EditError> {
        match target {
            PatternTarget::Existing(id) => {
                if !base.data().patterns.iter().any(|p| p.id == id) {
                    return Err(EditError::Missing(EntityIdentity::of(id)));
                }
                Ok(id)
            }
            PatternTarget::CreatedBy(position) => self
                .patterns
                .get(position.get())
                .copied()
                .flatten()
                .ok_or(EditError::Invalid(
                    "pattern dependency must name an earlier pattern factory",
                )),
        }
    }
    pub fn create_pattern(
        &mut self,
        candidate: &mut ProjectCandidate,
        base: &ProjectDocument,
        batch: &mut AllocationBatch,
        draft: PatternDraft,
        effects: &mut FactoryEffects<'_>,
    ) -> Result<(), EditError> {
        require_note_graph(base, draft.note_graph)?;
        let id = batch.allocate()?;
        let notes = draft
            .notes
            .into_iter()
            .map(|n| create_note(base, batch, n, effects))
            .collect::<Result<Vec<_>, _>>()?;
        let note_order = notes.iter().map(|n| n.id).collect();
        candidate.patterns.push(Pattern {
            id,
            name: draft.name,
            description: draft.description,
            length: draft.length,
            notes,
            note_order,
            node_slots: vec![],
            automation: vec![],
            note_graph: draft.note_graph,
        });
        effects.created.push(EntityIdentity::of(id));
        effects.touched.insert(EditedEntity::Pattern(id));
        self.pending_pattern = Some(id);
        Ok(())
    }
}
pub(super) struct FactoryEffects<'a> {
    pub created: &'a mut Vec<EntityIdentity>,
    pub touched: &'a mut BTreeSet<EditedEntity>,
    pub samples: &'a samples::SampleState,
}
fn require_note_graph(base: &ProjectDocument, graph: Option<GraphId>) -> Result<(), EditError> {
    if let Some(id) = graph
        && !base.data().note_graphs.iter().any(|g| g.id == id)
    {
        return Err(EditError::Missing(EntityIdentity::of(id)));
    }
    Ok(())
}
fn create_note(
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    draft: NoteDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<Note, EditError> {
    require_note_graph(base, draft.note_graph)?;
    let id = batch.allocate()?;
    let NoteDraft {
        start,
        duration,
        pitch,
        velocity,
        legato,
        glide,
        expression,
        ornament,
        note_graph,
    } = draft;
    effects.created.push(EntityIdentity::of(id));
    effects.touched.insert(EditedEntity::Note(id));
    Ok(Note {
        id,
        start,
        duration,
        pitch,
        velocity,
        legato,
        glide,
        expression,
        ornament,
        note_graph,
    })
}
fn create_node(
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    draft: NodeDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<GraphNode, EditError> {
    let id = batch.allocate()?;
    let definition = draft
        .factory
        .create(base, batch, effects.created, effects.samples)?;
    effects.created.push(EntityIdentity::of(id));
    effects.touched.insert(EditedEntity::Node(id));
    Ok(GraphNode {
        id,
        description: draft.description,
        definition,
    })
}
fn endpoint(endpoint: FactoryEndpoint, nodes: &[GraphNode]) -> Result<GraphEndpoint, EditError> {
    let node = nodes.get(endpoint.node.get()).ok_or(EditError::Invalid(
        "factory endpoint references an unavailable local node",
    ))?;
    Ok(GraphEndpoint {
        node: node.id,
        port: endpoint.port,
    })
}
fn create_graph(
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    draft: GraphDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<GraphDefinition, EditError> {
    let id = batch.allocate()?;
    effects.created.push(EntityIdentity::of(id));
    graph_content(base, batch, id, draft, effects)
}
fn graph_content(
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    id: GraphId,
    draft: GraphDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<GraphDefinition, EditError> {
    let nodes = draft
        .nodes
        .into_iter()
        .map(|n| create_node(base, batch, n, effects))
        .collect::<Result<Vec<_>, _>>()?;
    let mut edges = vec![];
    for connection in draft.connections {
        let edge = batch.allocate()?;
        edges.push(GraphEdge {
            id: edge,
            from: endpoint(connection.from, &nodes)?,
            to: endpoint(connection.to, &nodes)?,
        });
        effects.created.push(EntityIdentity::of(edge));
        effects.touched.insert(EditedEntity::Edge(edge));
    }
    let output = draft.output.map(|e| endpoint(e, &nodes)).transpose()?;
    effects.touched.insert(EditedEntity::Graph(id));
    let graph = GraphDefinition {
        id,
        nodes,
        edges,
        output,
    };
    for edge in &graph.edges {
        edits::validate_graph_connection(&graph, &edge.from, &edge.to)?;
    }
    Ok(graph)
}

pub(super) fn instrument(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    draft: InstrumentDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<Option<TrackId>, EditError> {
    if let crate::tuning::TuningSelection::Definition { tuning } = draft.performance.tuning {
        base.identity_table()
            .map_err(|_| EditError::Invalid("invalid captured base"))?
            .require(tuning)
            .map_err(|_| EditError::Missing(EntityIdentity::of(tuning)))?;
    }
    if let Some(tap) = draft.performance.sidechain {
        let identity = match tap.owner {
            crate::document::AudioTapOwner::Channel(id) => EntityIdentity::of(id),
            crate::document::AudioTapOwner::Bus(id) => EntityIdentity::of(id),
        };
        if !base
            .identity_table()
            .map_err(|_| EditError::Invalid("invalid captured base"))?
            .identities()
            .any(|id| id == identity)
        {
            return Err(EditError::Missing(identity));
        }
    }
    let id = batch.allocate()?;
    let patch_id = batch.allocate()?;
    let channel_id = batch.allocate()?;
    let graph = create_graph(base, batch, draft.patch.graph, effects)?;
    let inserts = create_graph(base, batch, draft.channel.graph, effects)?;
    let order = draft
        .channel
        .order
        .into_iter()
        .map(|p| {
            inserts
                .nodes
                .get(p.get())
                .map(|n| n.id)
                .ok_or(EditError::Invalid(
                    "effect order references an unavailable local node",
                ))
        })
        .collect::<Result<Vec<_>, _>>()?;
    candidate.instruments.push(InstrumentInstance {
        id,
        name: draft.name,
        description: draft.description,
        category: draft.category,
        color: draft.color,
        performance: draft.performance,
        trim: draft.trim,
        patch: PatchDefinition {
            id: patch_id,
            metadata: draft.patch.metadata,
            graph,
            output_trim: draft.patch.output_trim,
        },
        channel: ChannelStrip {
            id: channel_id,
            mix: draft.channel.mix,
            inserts,
            insert_order: order,
        },
    });
    effects.created.extend([
        EntityIdentity::of(id),
        EntityIdentity::of(patch_id),
        EntityIdentity::of(channel_id),
    ]);
    effects.touched.extend([
        EditedEntity::Instrument(id),
        EditedEntity::Patch(patch_id),
        EditedEntity::Channel(channel_id),
    ]);
    if let Some(track) = draft.track {
        for send in &track.sends {
            if !base.data().returns.iter().any(|b| b.id == send.target) {
                return Err(EditError::Missing(EntityIdentity::of(send.target)));
            }
        }
        let track_id = batch.allocate()?;
        candidate.tracks.push(Track::Instrument(InstrumentTrack {
            id: track_id,
            metadata: track.metadata,
            instrument: Some(id),
            mix: track.mix,
            sends: track.sends,
            automation: vec![],
        }));
        effects.created.push(EntityIdentity::of(track_id));
        effects.touched.insert(EditedEntity::Track(track_id));
        Ok(Some(track_id))
    } else {
        Ok(None)
    }
}
pub(super) fn add_node(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    graph: GraphId,
    draft: NodeDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<NodeId, EditError> {
    let node = create_node(base, batch, draft, effects)?;
    let id = node.id;
    candidate
        .dsp_graphs_mut()
        .find(|g| g.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))?
        .nodes
        .push(node);
    // Adding a node to an ordered effect graph explicitly appends it to order.
    if candidate.master.effects.id == graph {
        candidate.master.effect_order.push(id);
    }
    for bus in &mut candidate.returns {
        if bus.effects.id == graph {
            bus.effect_order.push(id);
        }
    }
    for instrument in &mut candidate.instruments {
        if instrument.channel.inserts.id == graph {
            instrument.channel.insert_order.push(id);
        }
    }
    effects.touched.insert(EditedEntity::Graph(graph));
    Ok(id)
}
pub(super) fn create_return(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    draft: ReturnDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<(), EditError> {
    let ReturnDraft {
        metadata,
        mix,
        effects: drafts,
    } = draft;
    let id = batch.allocate()?;
    let graph = batch.allocate()?;
    effects
        .created
        .extend([EntityIdentity::of(id), EntityIdentity::of(graph)]);
    effects
        .touched
        .extend([EditedEntity::Bus(id), EditedEntity::Graph(graph)]);
    let nodes = drafts
        .into_iter()
        .map(|node| create_node(base, batch, node, effects))
        .collect::<Result<Vec<_>, _>>()?;
    candidate.returns.push(crate::document::ReturnBus {
        id,
        metadata,
        mix,
        effect_order: nodes.iter().map(|node| node.id).collect(),
        effects: GraphDefinition {
            id: graph,
            nodes,
            edges: Vec::new(),
            output: None,
        },
        sends: Vec::new(),
    });
    Ok(())
}
pub(super) fn add_note(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    pattern: PatternId,
    draft: NoteDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<NoteId, EditError> {
    let note = create_note(base, batch, draft, effects)?;
    let pattern = candidate
        .patterns
        .iter_mut()
        .find(|p| p.id == pattern)
        .ok_or(EditError::Missing(EntityIdentity::of(pattern)))?;
    let id = note.id;
    pattern.note_order.push(id);
    pattern.notes.push(note);
    effects.touched.insert(EditedEntity::Pattern(pattern.id));
    Ok(id)
}

/// Existing structural identities survive; every replacement child is minted anew.
pub(super) fn replace_patch(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    instrument: InstrumentId,
    draft: PatchDraft,
    effects: &mut FactoryEffects<'_>,
) -> Result<(), EditError> {
    let target = candidate
        .instruments
        .iter_mut()
        .find(|i| i.id == instrument)
        .ok_or(EditError::Missing(EntityIdentity::of(instrument)))?;
    let patch = &mut target.patch;
    // The caller's compound edit may not mint children and then discard them.
    // Diagnose that intent before the independent declaration census, whose
    // failures remain internal factory/audit defects.
    if patch
        .graph
        .nodes
        .iter()
        .any(|node| effects.created.contains(&EntityIdentity::of(node.id)))
        || patch
            .graph
            .edges
            .iter()
            .any(|edge| effects.created.contains(&EntityIdentity::of(edge.id)))
    {
        return Err(EditError::Invalid(
            "patch replacement cannot remove staged child creations",
        ));
    }
    effects
        .touched
        .extend(patch.graph.nodes.iter().map(|n| EditedEntity::Node(n.id)));
    effects
        .touched
        .extend(patch.graph.edges.iter().map(|e| EditedEntity::Edge(e.id)));
    let graph = graph_content(base, batch, patch.graph.id, draft.graph, effects)?;
    patch.metadata = draft.metadata;
    patch.output_trim = draft.output_trim;
    patch.graph = graph;
    effects.touched.insert(EditedEntity::Patch(patch.id));
    Ok(())
}
