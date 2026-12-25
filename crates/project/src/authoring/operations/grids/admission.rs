//! Existing references must resolve before this transaction began.
use super::*;
use crate::document::DocumentWalk;

pub(in crate::authoring::operations) fn require_node(
    data: &ProjectCandidate,
    graph: GraphId,
    node: NodeId,
) -> Result<(), EditError> {
    if data
        .note_graphs
        .iter()
        .any(|g| g.id == graph && g.nodes.iter().any(|n| n.id == node))
        || data
            .mod_grids
            .iter()
            .any(|g| g.data().id == graph && g.data().nodes.iter().any(|n| n.id == node))
    {
        Ok(())
    } else {
        Err(EditError::Missing(EntityIdentity::of(node)))
    }
}

pub(super) fn check(base: &ProjectCandidate, edit: &GridEdit) -> Result<(), EditError> {
    use GridEdit::*;
    match *edit {
        CreateNote | CreateMod => Ok(()),
        AddNote { graph, .. }
        | AddMod { graph, .. }
        | Output {
            graph,
            output: NoteGridOutput::Source,
        } => {
            if base.note_graphs.iter().any(|g| g.id == graph)
                || base.mod_grids.iter().any(|g| g.data().id == graph)
            {
                Ok(())
            } else {
                Err(EditError::Missing(EntityIdentity::of(graph)))
            }
        }
        Scope {
            graph,
            scope,
            ref tracks,
        } => scope_tracks(base, graph, scope, tracks),
        Output {
            graph,
            output: NoteGridOutput::Node(node),
        }
        | Remove { graph, node } => require_node(base, graph, node),
        NoteCable {
            graph, from, to, ..
        } => {
            require_node(base, graph, from)?;
            require_node(base, graph, to)
        }
        ModCable {
            graph,
            ref from,
            ref to,
        } => {
            require_node(base, graph, from.node)?;
            require_node(base, graph, to.node)
        }
        Disconnect { graph, edge } => {
            if base
                .note_graphs
                .iter()
                .any(|g| g.id == graph && g.edges.iter().any(|e| e.id == edge))
                || base
                    .mod_grids
                    .iter()
                    .any(|g| g.data().id == graph && g.data().edges.iter().any(|e| e.id == edge))
            {
                Ok(())
            } else {
                Err(EditError::Missing(EntityIdentity::of(edge)))
            }
        }
    }
}

/// A new assignment needs a track that plays an instrument. One that the grid
/// already has may stay, so that a loaded project can always be edited.
fn scope_tracks(
    base: &ProjectCandidate,
    graph: GraphId,
    scope: ModGridScope,
    tracks: &[TrackId],
) -> Result<(), EditError> {
    let grid = base
        .mod_grids
        .iter()
        .map(|grid| grid.data())
        .find(|grid| grid.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
    if scope == ModGridScope::Global && !tracks.is_empty() {
        return Err(EditError::Invalid(
            "A global Mod Grid cannot have assigned tracks",
        ));
    }
    for id in tracks {
        let track = base
            .tracks
            .iter()
            .find(|track| track.id() == *id)
            .ok_or(EditError::Missing(EntityIdentity::of(*id)))?;
        if !matches!(track, Track::Instrument(_)) && !grid.assigned_tracks.contains(id) {
            return Err(EditError::Invalid(
                "A Mod Grid can only be assigned to an instrument track",
            ));
        }
    }
    Ok(())
}

mod hosted;
pub(super) use hosted::allocate_owned;

fn existing(base: &ProjectDocument) -> Result<BTreeSet<EntityIdentity>, EditError> {
    Ok(base
        .identity_table()
        .map_err(|_| EditError::Invalid("Invalid base identity table"))?
        .identities()
        .collect())
}

pub(in crate::authoring::operations) fn references(
    data: &ProjectCandidate,
    node: NodeId,
    base: &ProjectDocument,
) -> Result<(), EditError> {
    let Some(grid) = data
        .mod_grids
        .iter()
        .find(|g| g.data().nodes.iter().any(|n| n.id == node))
    else {
        return Ok(());
    };
    let Some(target) = grid.data().nodes.iter().find(|n| n.id == node) else {
        return Err(EditError::Missing(EntityIdentity::of(node)));
    };
    match &target.config {
        // Matrix routes and typed child bindings are checked before remapping.
        // SetGridField can only edit a hosted module's seed.
        ModGridConfig::Module { definition, .. }
            if matches!(definition.as_ref(), NodeDefinition::ModMatrix(_)) =>
        {
            return Ok(());
        }
        ModGridConfig::Macro { .. }
        | ModGridConfig::MidiCc { .. }
        | ModGridConfig::Transport { .. } => return Ok(()),
        _ => {}
    }
    let mut walk = DocumentWalk::new();
    // Check only this intent's payload, never other operations' effects.
    let mut isolated = grid.candidate();
    isolated.nodes.retain(|n| n.id == node);
    isolated.edges.clear();
    isolated.assigned_tracks.clear();
    crate::mod_grid::ModGridDefinition::try_from(isolated)
        .map_err(crate::authoring::parameter_fields::FieldError::Grid)?
        .walk(&mut walk);
    let known = existing(base)?;
    if let Some(id) = walk.referenced_entities().find(|id| !known.contains(id)) {
        return Err(EditError::Missing(id));
    }
    Ok(())
}
