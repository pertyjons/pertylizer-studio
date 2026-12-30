//! Explicit record replacement and non-owning editor-reference repairs.
use super::*;
use crate::{
    editor::{
        CanvasPosition, EditorLayoutScope, EditorLayoutVersion, GraphLayout, NodeLayout,
        VoiceLaneIndex,
    },
    identity::EditorLayoutId,
    patterns::ClipLength,
};
#[derive(Debug, Clone, PartialEq)]
pub enum EditorEdit {
    SetGridPosition {
        graph: GraphId,
        node: NodeId,
        position: CanvasPosition,
    },
    /// Save a DSP module's canvas position. A graph without a layout gets one,
    /// spanning the whole instrument unless its other graph already has its own.
    SetNodePosition {
        graph: GraphTarget,
        node: NodeTarget,
        position: CanvasPosition,
    },
    /// Remove this node from positions, membership and exposed ports while retaining groups.
    RemoveNodeReferences {
        layout: EditorLayoutId,
        node: NodeId,
    },
    SetFocusedInstrument(Option<InstrumentId>),
    SetNoteLane {
        note: NoteId,
        lane: Option<VoiceLaneIndex>,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub struct PatternProperties {
    pub name: String,
    pub description: String,
    pub length: ClipLength,
    pub note_graph: Option<GraphId>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum MusicalEdit {
    /// Retain the source pattern, placement identity and node bindings.
    SetPlacement {
        placement: PlacementId,
        track: TrackId,
        start: SongTick,
        length_override: Option<TickSpan>,
        loop_mode: LoopMode,
        transpose: Transpose,
        gain: LinearGain,
    },
    ReplaceNote {
        pattern: PatternTarget,
        note: NoteId,
        draft: NoteDraft,
    },
    SetPatternProperties {
        pattern: PatternTarget,
        properties: PatternProperties,
    },
}
pub(super) fn editor(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    batch: &mut AllocationBatch,
    edit: EditorEdit,
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    match edit {
        EditorEdit::SetGridPosition {
            graph,
            node,
            position,
        } => {
            grids::require_node(base.data(), graph, node)?;
            grids::require_node(candidate, graph, node)?;
            save_position(candidate, batch, graph, node, position, created, touched)?;
        }
        EditorEdit::SetNodePosition {
            graph,
            node,
            position,
        } => {
            let graph = locals::graph(base, registry, graph)?;
            let node = locals::node(base, registry, graph, node)?;
            if !candidate
                .dsp_graph_captures()
                .any(|g| g.graph().id == graph && g.graph().nodes.iter().any(|n| n.id == node))
            {
                return Err(EditError::Missing(EntityIdentity::of(node)));
            }
            save_position(candidate, batch, graph, node, position, created, touched)?;
        }
        EditorEdit::RemoveNodeReferences { layout, node } => {
            if !base.data().dsp_nodes().any(|n| n.id == node)
                && crate::authoring::parameter_fields::grid::GridSource::find(base.data(), node)
                    .is_none()
            {
                return Err(EditError::Missing(EntityIdentity::of(node)));
            }
            if !base.data().editor.layouts.iter().any(|l| l.id == layout) {
                return Err(EditError::Missing(EntityIdentity::of(layout)));
            }
            let target = candidate
                .editor
                .layouts
                .iter_mut()
                .find(|l| l.id == layout)
                .ok_or(EditError::Missing(EntityIdentity::of(layout)))?;
            remove_references(target, node, touched);
        }
        EditorEdit::SetFocusedInstrument(instrument) => {
            if let Some(id) = instrument
                && !base.data().instruments.iter().any(|i| i.id == id)
            {
                return Err(EditError::Missing(EntityIdentity::of(id)));
            }
            candidate.editor.focused_instrument = instrument;
            touched.insert(EditedEntity::ProjectEditor);
        }
        EditorEdit::SetNoteLane { note, lane } => {
            if !base
                .data()
                .patterns
                .iter()
                .any(|p| p.notes.iter().any(|n| n.id == note))
            {
                return Err(EditError::Missing(EntityIdentity::of(note)));
            }
            candidate
                .editor
                .note_lanes
                .retain(|intent| intent.note != note);
            if let Some(lane) = lane {
                candidate
                    .editor
                    .note_lanes
                    .push(crate::editor::NoteLaneIntent { note, lane });
            }
            touched.insert(EditedEntity::ProjectEditor);
        }
    }
    Ok(())
}
/// The layout that covers a DSP graph, created when the project has none.
fn layout_for<'a>(
    candidate: &'a mut ProjectCandidate,
    batch: &mut AllocationBatch,
    graph: GraphId,
    created: &mut Vec<EntityIdentity>,
) -> Result<&'a mut GraphLayout, EditError> {
    let owner = candidate
        .instruments
        .iter()
        .find(|i| i.patch.graph.id == graph || i.channel.inserts.id == graph)
        .map(|i| (i.id, [i.patch.graph.id, i.channel.inserts.id]));
    let covers = |scope: EditorLayoutScope, graph: GraphId| match scope {
        EditorLayoutScope::Graph { graph: id } => id == graph,
        EditorLayoutScope::Instrument { instrument } => {
            owner.is_some_and(|(id, graphs)| id == instrument && graphs.contains(&graph))
        }
    };
    let layouts = &mut candidate.editor.layouts;
    let index = match layouts.iter().position(|l| covers(l.scope, graph)) {
        Some(index) => index,
        None => {
            let scope = match owner {
                // One graph may have at most one layout, so a sibling graph
                // with its own layout rules out the instrument-wide scope.
                Some((instrument, graphs))
                    if !graphs
                        .iter()
                        .any(|g| layouts.iter().any(|l| covers(l.scope, *g))) =>
                {
                    EditorLayoutScope::Instrument { instrument }
                }
                _ => EditorLayoutScope::Graph { graph },
            };
            let id = batch.allocate()?;
            created.push(EntityIdentity::of(id));
            layouts.push(GraphLayout {
                version: EditorLayoutVersion,
                id,
                scope,
                nodes: vec![],
                groups: vec![],
                viewport: None,
            });
            layouts.len() - 1
        }
    };
    layouts
        .get_mut(index)
        .ok_or(EditError::Invalid("editor layout is unavailable"))
}
pub(super) fn musical(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    registry: &factories::FactoryState,
    edit: MusicalEdit,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    match edit {
        MusicalEdit::SetPlacement {
            placement,
            track,
            start,
            length_override,
            loop_mode,
            transpose,
            gain,
        } => {
            if !base.data().tracks.iter().any(|t| t.id() == track)
                || !candidate.tracks.iter().any(|t| t.id() == track)
            {
                return Err(EditError::Missing(EntityIdentity::of(track)));
            }
            if !base
                .data()
                .placements
                .iter()
                .any(|p| matches!(p,Placement::Pattern(p) if p.id==placement))
            {
                return Err(EditError::Missing(EntityIdentity::of(placement)));
            }
            let Some(Placement::Pattern(p)) = candidate
                .placements
                .iter_mut()
                .find(|p| p.id() == placement)
            else {
                return Err(EditError::Missing(EntityIdentity::of(placement)));
            };
            p.track = track;
            p.start = start;
            p.length_override = length_override;
            p.loop_mode = loop_mode;
            p.transpose = transpose;
            p.gain = gain;
            touched.insert(EditedEntity::Placement(placement));
        }
        MusicalEdit::ReplaceNote {
            pattern,
            note,
            draft,
        } => {
            let pattern = registry.pattern(base, pattern)?;
            if !base
                .data()
                .patterns
                .iter()
                .any(|p| p.id == pattern && p.notes.iter().any(|n| n.id == note))
            {
                return Err(EditError::Missing(EntityIdentity::of(note)));
            }
            require_note_graph(base, draft.note_graph)?;
            let target = candidate
                .patterns
                .iter_mut()
                .find(|p| p.id == pattern)
                .and_then(|p| p.notes.iter_mut().find(|n| n.id == note))
                .ok_or(EditError::Missing(EntityIdentity::of(note)))?;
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
            *target = crate::notes::Note {
                id: note,
                start,
                duration,
                pitch,
                velocity,
                legato,
                glide,
                expression,
                ornament,
                note_graph,
            };
            touched.insert(EditedEntity::Note(note));
        }
        MusicalEdit::SetPatternProperties {
            pattern,
            properties,
        } => {
            let id = registry.pattern(base, pattern)?;
            require_note_graph(base, properties.note_graph)?;
            let target = candidate
                .patterns
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or(EditError::Missing(EntityIdentity::of(id)))?;
            let PatternProperties {
                name,
                description,
                length,
                note_graph,
            } = properties;
            target.name = name;
            target.description = description;
            target.length = length;
            target.note_graph = note_graph;
            touched.insert(EditedEntity::Pattern(id));
        }
    }
    Ok(())
}
fn require_note_graph(base: &ProjectDocument, graph: Option<GraphId>) -> Result<(), EditError> {
    if let Some(id) = graph
        && !base.data().note_graphs.iter().any(|g| g.id == id)
    {
        return Err(EditError::Missing(EntityIdentity::of(id)));
    }
    Ok(())
}
pub(super) fn save_position(
    candidate: &mut ProjectCandidate,
    batch: &mut AllocationBatch,
    graph: GraphId,
    node: NodeId,
    position: CanvasPosition,
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let layout = layout_for(candidate, batch, graph, created)?;
    match layout.nodes.iter_mut().find(|n| n.node == node) {
        Some(entry) => entry.position = position,
        None => layout.nodes.push(NodeLayout { node, position }),
    }
    touched.insert(EditedEntity::Layout(layout.id));
    Ok(())
}

pub(super) fn remove_references(
    target: &mut GraphLayout,
    node: NodeId,
    touched: &mut BTreeSet<EditedEntity>,
) {
    target.nodes.retain(|n| n.node != node);
    for group in &mut target.groups {
        group.members.retain(|id| *id != node);
        group.inputs.retain(|p| p.node != node);
        group.outputs.retain(|p| p.node != node);
        touched.insert(EditedEntity::Group(group.id));
    }
    touched.insert(EditedEntity::Layout(target.id));
}
