//! Grid edits keep native node and edge order, allocating identities in the operation batch.
mod admission;
mod cables;
use super::*;
use crate::{
    graph::GraphEndpoint,
    mod_grid::{
        ModGridCandidate, ModGridConfig, ModGridEdge, ModGridNode, ModGridScope, ModGridVersion,
    },
    note_grid::{
        NoteGrid, NoteGridConfig, NoteGridEdge, NoteGridNode, NoteGridOutput, NoteInput,
        NoteSignal, check_topology,
    },
};
pub(super) use admission::{references, require_node};
use cables::check_mod_ports;

#[derive(Clone, Debug, PartialEq)]
pub enum GridEdit {
    CreateNote,
    CreateMod,
    AddNote {
        graph: GraphId,
        config: NoteGridConfig,
        position: Option<crate::editor::CanvasPosition>,
    },
    AddMod {
        graph: GraphId,
        config: Box<ModGridConfig>,
        position: Option<crate::editor::CanvasPosition>,
    },
    NoteCable {
        graph: GraphId,
        from: NodeId,
        to: NodeId,
        signal: NoteSignal,
        input: NoteInput,
    },
    ModCable {
        graph: GraphId,
        from: GraphEndpoint,
        to: GraphEndpoint,
    },
    Remove {
        graph: GraphId,
        node: NodeId,
    },
    Disconnect {
        graph: GraphId,
        edge: EdgeId,
    },
    Output {
        graph: GraphId,
        output: NoteGridOutput,
    },
    /// Replaces where a Mod Grid runs: once for the project, or once for every
    /// listed track. A global grid lists none.
    Scope {
        graph: GraphId,
        scope: ModGridScope,
        tracks: Vec<TrackId>,
    },
}

fn modulation(
    data: &mut ProjectCandidate,
    graph: GraphId,
    edit: impl FnOnce(&mut ModGridCandidate),
) -> Result<(), EditError> {
    let grid = data
        .mod_grids
        .iter_mut()
        .find(|g| g.data().id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
    let mut next = grid.candidate();
    edit(&mut next);
    *grid = next
        .try_into()
        .map_err(super::super::parameter_fields::FieldError::Grid)?;
    Ok(())
}

pub(super) fn apply(
    data: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    edit: GridEdit,
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    admission::check(base.data(), &edit)?;
    let graph = match edit {
        GridEdit::CreateNote => {
            let id: GraphId = batch.allocate()?;
            data.note_graphs.push(NoteGrid {
                id,
                name: format!("Note Grid {}", id.as_u64()),
                description: String::new(),
                color: None,
                nodes: vec![],
                edges: vec![],
                output: NoteGridOutput::Source,
            });
            created.push(EntityIdentity::of(id));
            id
        }
        GridEdit::CreateMod => {
            let id: GraphId = batch.allocate()?;
            data.mod_grids.push(
                ModGridCandidate {
                    version: ModGridVersion,
                    id,
                    name: format!("Mod Grid {}", id.as_u64()),
                    description: String::new(),
                    color: None,
                    scope: ModGridScope::Global,
                    assigned_tracks: vec![],
                    nodes: vec![],
                    edges: vec![],
                }
                .try_into()
                .map_err(super::super::parameter_fields::FieldError::Grid)?,
            );
            created.push(EntityIdentity::of(id));
            id
        }
        GridEdit::AddNote {
            graph,
            config,
            position,
        } => {
            let id = batch.allocate()?;
            note(data, graph)?.nodes.push(NoteGridNode {
                id,
                description: String::new(),
                config,
            });
            created.push(EntityIdentity::of(id));
            if let Some(position) = position {
                editing::save_position(data, batch, graph, id, position, created, touched)?;
            }
            touched.insert(EditedEntity::Node(id));
            graph
        }
        GridEdit::AddMod {
            graph,
            mut config,
            position,
        } => {
            let id = batch.allocate()?;
            created.push(EntityIdentity::of(id));
            admission::allocate_owned(&mut config, base, batch, created)?;
            modulation(data, graph, |g| {
                g.nodes.push(ModGridNode {
                    id,
                    description: String::new(),
                    config: *config,
                })
            })?;
            references(data, id, base)?;
            if let Some(position) = position {
                editing::save_position(data, batch, graph, id, position, created, touched)?;
            }
            touched.insert(EditedEntity::Node(id));
            graph
        }
        GridEdit::NoteCable {
            graph,
            from,
            to,
            signal,
            input,
        } => {
            let id = batch.allocate()?;
            let grid = note(data, graph)?;
            grid.edges.push(NoteGridEdge {
                id,
                from,
                to,
                signal,
                input,
            });
            check_topology(grid).map_err(|_| {
                EditError::Invalid("Invalid note connection, occupied port or cycle")
            })?;
            created.push(EntityIdentity::of(id));
            touched.insert(EditedEntity::Edge(id));
            graph
        }
        GridEdit::ModCable { graph, from, to } => {
            check_mod_ports(data, graph, &from, &to)?;
            let id = batch.allocate()?;
            modulation(data, graph, |g| g.edges.push(ModGridEdge { id, from, to }))?;
            created.push(EntityIdentity::of(id));
            touched.insert(EditedEntity::Edge(id));
            graph
        }
        GridEdit::Remove { graph, node } => {
            remove(data, graph, node, touched)?;
            graph
        }
        GridEdit::Disconnect { graph, edge } => {
            if let Some(grid) = data
                .note_graphs
                .iter_mut()
                .find(|g| g.id == graph && g.edges.iter().any(|e| e.id == edge))
            {
                grid.edges.retain(|e| e.id != edge);
            } else if data
                .mod_grids
                .iter()
                .any(|g| g.data().id == graph && g.data().edges.iter().any(|e| e.id == edge))
            {
                modulation(data, graph, |g| g.edges.retain(|e| e.id != edge))?;
            } else {
                return Err(EditError::Missing(EntityIdentity::of(edge)));
            }
            touched.insert(EditedEntity::Edge(edge));
            graph
        }
        GridEdit::Output { graph, output } => {
            let grid = note(data, graph)?;
            grid.output = output;
            check_topology(grid).map_err(|_| EditError::Invalid("Invalid note output or cycle"))?;
            graph
        }
        GridEdit::Scope {
            graph,
            scope,
            tracks,
        } => {
            modulation(data, graph, |g| {
                g.scope = scope;
                g.assigned_tracks = tracks;
            })?;
            graph
        }
    };
    touched.insert(EditedEntity::Graph(graph));
    Ok(())
}

fn note(data: &mut ProjectCandidate, graph: GraphId) -> Result<&mut NoteGrid, EditError> {
    data.note_graphs
        .iter_mut()
        .find(|g| g.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))
}

fn remove(
    data: &mut ProjectCandidate,
    graph: GraphId,
    node: NodeId,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let attached = EditError::Invalid(
        "Disconnect the module and choose a different output before removing it",
    );
    if let Some(g) = data
        .note_graphs
        .iter_mut()
        .find(|g| g.id == graph && g.nodes.iter().any(|n| n.id == node))
    {
        if g.output == NoteGridOutput::Node(node)
            || g.edges.iter().any(|e| e.from == node || e.to == node)
        {
            return Err(attached);
        }
        g.nodes.retain(|n| n.id != node);
    } else if let Some(g) = data
        .mod_grids
        .iter()
        .map(|g| g.data())
        .find(|g| g.id == graph && g.nodes.iter().any(|n| n.id == node))
    {
        if g.edges
            .iter()
            .any(|e| e.from.node == node || e.to.node == node)
        {
            return Err(attached);
        }
        modulation(data, graph, |g| g.nodes.retain(|n| n.id != node))?;
    } else {
        return Err(EditError::Missing(EntityIdentity::of(node)));
    }
    if let Some(layout) = data
        .editor
        .layouts
        .iter_mut()
        .find(|l| l.scope.graph() == Some(graph))
    {
        editing::remove_references(layout, node, touched);
    }
    touched.insert(EditedEntity::Node(node));
    Ok(())
}

#[cfg(test)]
mod tests;
