//! Explicit record replacement and non-owning editor-reference repairs.
use super::*;
use crate::{
    editor::{
        CanvasPosition, EditorLayoutScope, EditorLayoutVersion, EditorRowGrid, GraphLayout,
        NodeLayout, VoiceLaneIndex,
    },
    identity::{EditorLayoutId, GroupId},
    patterns::ClipLength,
    script_parameters::ScriptStoredValue,
    values::ProjectColor,
};
/// One presentation setting of a module group. Membership, position and
/// exposed ports stay unchanged.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupProperty {
    Name(String),
    /// `None` removes the authored color.
    Color(Option<ProjectColor>),
    Collapsed(bool),
}
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptValue {
    pub name: crate::values::ParameterKey,
    pub value: crate::script_parameters::ScriptKnobValue,
}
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
    SetGroupProperty {
        layout: EditorLayoutId,
        group: GroupId,
        property: GroupProperty,
    },
    /// Remove this node from positions, membership and exposed ports while retaining groups.
    RemoveNodeReferences {
        layout: EditorLayoutId,
        node: NodeId,
    },
    SetFocusedInstrument(Option<InstrumentTarget>),
    SetRowGrid(EditorRowGrid),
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
    SetNoteOrder {
        pattern: PatternTarget,
        order: Vec<NoteId>,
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
        EditorEdit::SetGroupProperty {
            layout,
            group,
            property,
        } => {
            base.data()
                .editor
                .layouts
                .iter()
                .find(|l| l.id == layout)
                .ok_or(EditError::Missing(EntityIdentity::of(layout)))?
                .groups
                .iter()
                .find(|g| g.id == group)
                .ok_or(EditError::Missing(EntityIdentity::of(group)))?;
            let target = candidate
                .editor
                .layouts
                .iter_mut()
                .find(|l| l.id == layout)
                .and_then(|l| l.groups.iter_mut().find(|g| g.id == group))
                .ok_or(EditError::Missing(EntityIdentity::of(group)))?;
            match property {
                GroupProperty::Name(v) => target.name = v,
                GroupProperty::Color(v) => target.color = v,
                GroupProperty::Collapsed(v) => target.collapsed = v,
            }
            touched.insert(EditedEntity::Group(group));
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
        EditorEdit::SetFocusedInstrument(target) => {
            let instrument = target
                .map(|t| locals::instrument(base, registry, t))
                .transpose()?;
            candidate.editor.focused_instrument = instrument;
            touched.insert(EditedEntity::ProjectEditor);
        }
        EditorEdit::SetRowGrid(grid) => {
            candidate.editor.row_grid = grid;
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
        MusicalEdit::SetNoteOrder { pattern, order } => {
            let id = registry.pattern(base, pattern)?;
            for note in &order {
                if !base
                    .data()
                    .patterns
                    .iter()
                    .any(|p| p.id == id && p.notes.iter().any(|n| n.id == *note))
                {
                    return Err(EditError::Missing(EntityIdentity::of(*note)));
                }
            }
            candidate
                .patterns
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or(EditError::Missing(EntityIdentity::of(id)))?
                .note_order = order;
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
pub(super) fn script_values(
    candidate: &mut ProjectCandidate,
    graph: GraphId,
    node: NodeId,
    values: Vec<ScriptValue>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let target = candidate
        .dsp_graphs_mut()
        .find(|g| g.id == graph)
        .and_then(|g| g.nodes.iter_mut().find(|n| n.id == node))
        .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
    let NodeDefinition::Script(definition) = &mut target.definition else {
        return Err(EditError::ParameterKind);
    };
    let values = values
        .into_iter()
        .map(|v| {
            let id = definition
                .parameters()
                .get(&v.name)
                .ok_or(EditError::Invalid(
                    "Script value name has no existing or explicitly staged reservation",
                ))?;
            Ok(ScriptStoredValue { id, value: v.value })
        })
        .collect::<Result<Vec<_>, EditError>>()?;
    *definition = definition.with_values(values)?;
    touched.insert(EditedEntity::Node(node));
    Ok(())
}

/// Explicit source/reservation edits use SetScriptSource; this is a helper for
/// typed same-kind native configuration replacement, including every field.
/// ModMatrix hosted references require their own vocabulary and refuse explicitly.
pub(super) fn configuration(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    graph: GraphId,
    node: NodeId,
    factory: NativeNodeFactory,
    effects: &mut factories::FactoryEffects<'_>,
) -> Result<(), EditError> {
    let target = candidate
        .dsp_graphs_mut()
        .find(|g| g.id == graph)
        .and_then(|g| g.nodes.iter_mut().find(|n| n.id == node))
        .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
    if matches!(target.definition, NodeDefinition::ModMatrix(_)) {
        return Err(EditError::Invalid(
            "ModMatrix configuration requires hosted-reference authoring vocabulary",
        ));
    }
    if matches!(factory, NativeNodeFactory::Script { .. }) {
        return Err(EditError::Invalid(
            "Script configuration uses explicit source, reservation and value operations",
        ));
    }
    let configuration = factory.create(base, batch, effects.created, effects.samples)?;
    if std::mem::discriminant(&configuration) != std::mem::discriminant(&target.definition) {
        return Err(EditError::ParameterKind);
    }
    target.definition = configuration;
    effects.touched.insert(EditedEntity::Node(node));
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
