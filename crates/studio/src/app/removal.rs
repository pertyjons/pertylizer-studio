//! What goes together with something the user removes, and why it has to stay.
//!
//! The document refuses an edit that leaves a reference behind. These edits take along
//! what belongs to the removed object, and name the ordinary uses that keep it.
use super::mixer::chain::in_use;
use crate::{document::Error, views::grid::Grid};
use perty_project::{
    authoring::{
        operations::{
            AutomationEdit, DeleteEntity, EditorEdit, GraphEdit, GridEdit, ProjectOperation as Op,
        },
        revision::ProjectSnapshot,
    },
    document::{ProjectCandidate, Track},
    editor::EditorLayoutScope,
    graph::{GraphDefinition, NodeDefinition},
    identity::{InstrumentId, NodeId, PatternId, SampleId, SampleMapId, TrackId},
    mod_grid::ModGridScope,
    note_grid::NoteGridOutput,
    timeline::Placement,
};
use std::collections::BTreeSet;

/// How many names a message lists.
const NAMES: usize = 3;

/// Removes a track with its clips and takes it out of the Mod Grids that run for it.
/// The clips' patterns stay.
pub(super) fn track(snapshot: &ProjectSnapshot, id: TrackId) -> Vec<Op> {
    let data = snapshot.document().data();
    let clips = data.placements.iter().filter(|clip| clip.track() == id);
    let mut ops: Vec<_> = clips
        .map(|clip| Op::Delete(DeleteEntity::Placement(clip.id())))
        .collect();
    for grid in &data.mod_grids {
        let grid = grid.data();
        if !grid.assigned_tracks.contains(&id) {
            continue;
        }
        let mut tracks = grid.assigned_tracks.clone();
        // A global grid ignores any tracks that a loaded project lists for it.
        tracks.retain(|track| *track != id && grid.scope == ModGridScope::Track);
        ops.push(Op::Grid(GridEdit::Scope {
            graph: grid.id,
            scope: grid.scope,
            tracks,
        }));
    }
    ops.push(Op::Delete(DeleteEntity::Track(id)));
    ops
}

/// Removes a pattern that no clip plays. Its Note Grids stay.
pub(super) fn pattern(snapshot: &ProjectSnapshot, id: PatternId) -> Result<Vec<Op>, Error> {
    let data = snapshot.document().data();
    let pattern = (data.patterns.iter().find(|p| p.id == id)).ok_or("Pattern removed")?;
    let tracks: BTreeSet<_> = (data.placements.iter())
        .filter_map(|clip| match clip {
            Placement::Pattern(clip) if clip.pattern == id => Some(clip.track),
            _ => None,
        })
        .collect();
    let named = data.tracks.iter().filter(|t| tracks.contains(&t.id()));
    unused(
        "pattern",
        "clips on",
        named.map(track_name),
        "Remove those clips first",
    )?;
    let notes: BTreeSet<_> = pattern.notes.iter().map(|note| note.id).collect();
    let lanes = data.editor.note_lanes.iter();
    let mut ops: Vec<_> = lanes
        .filter(|lane| notes.contains(&lane.note))
        .map(|lane| {
            Op::Editor(EditorEdit::SetNoteLane {
                note: lane.note,
                lane: None,
            })
        })
        .collect();
    ops.push(Op::Delete(DeleteEntity::Pattern(id)));
    Ok(ops)
}

/// Removes an instrument that no track plays, with its saved module positions. A clip
/// that moved to another instrument keeps no module of this one.
pub(super) fn instrument(snapshot: &ProjectSnapshot, id: InstrumentId) -> Result<Vec<Op>, Error> {
    let data = snapshot.document().data();
    let instance = (data.instruments.iter().find(|i| i.id == id)).ok_or("Instrument removed")?;
    let players = (data.tracks.iter())
        .filter(|track| matches!(track, Track::Instrument(track) if track.instrument == Some(id)));
    unused(
        "instrument",
        "the tracks",
        players.map(track_name),
        "Remove them or give them another instrument first",
    )?;
    let graphs = [instance.patch.graph.id, instance.channel.inserts.id];
    let layouts = data
        .editor
        .layouts
        .iter()
        .filter(|layout| match layout.scope {
            EditorLayoutScope::Graph { graph } => graphs.contains(&graph),
            EditorLayoutScope::Instrument { instrument } => instrument == id,
        });
    let mut ops: Vec<_> = layouts
        .map(|layout| Op::Delete(DeleteEntity::EditorLayout(layout.id)))
        .collect();
    for clip in &data.placements {
        let Placement::Pattern(clip) = clip else {
            continue;
        };
        for binding in &clip.node_bindings {
            if binding.node.is_some_and(|node| instance.has_module(node)) {
                ops.push(Op::Automation(AutomationEdit::BindSlot {
                    placement: clip.id,
                    slot: binding.slot,
                    node: None,
                }));
            }
        }
    }
    if data.editor.focused_instrument == Some(id) {
        ops.push(Op::Editor(EditorEdit::SetFocusedInstrument(None)));
    }
    ops.push(Op::Delete(DeleteEntity::Instrument(id)));
    Ok(ops)
}

/// Removes a module with its cables and saved position. What names it from outside its
/// graph stays and refuses the edit. `order` lists the effects of a chain.
pub(super) fn module(
    data: &ProjectCandidate,
    graph: &GraphDefinition,
    order: &[NodeId],
    node: NodeId,
) -> Vec<Op> {
    let mut ops: Vec<_> = (data.editor.layouts.iter())
        .filter(|layout| {
            layout.nodes.iter().any(|placed| placed.node == node)
                || layout.groups.iter().any(|group| {
                    group.members.contains(&node)
                        || (group.inputs.iter().chain(&group.outputs)).any(|port| port.node == node)
                })
        })
        .map(|layout| {
            Op::Editor(EditorEdit::RemoveNodeReferences {
                layout: layout.id,
                node,
            })
        })
        .collect();
    let id = graph.id;
    let cables = graph.edges.iter();
    ops.extend(
        cables
            .filter(|edge| edge.from.node == node || edge.to.node == node)
            .map(|edge| {
                Op::Graph(GraphEdit::Disconnect {
                    graph: id,
                    edge: edge.id,
                })
            }),
    );
    if (graph.output.as_ref()).is_some_and(|output| output.node == node) {
        ops.push(Op::Graph(GraphEdit::SetOutput {
            graph: id,
            output: None,
        }));
    }
    if order.contains(&node) {
        let kept = order.iter().copied().filter(|id| *id != node);
        ops.push(Op::Graph(GraphEdit::SetEffectOrder {
            graph: id,
            order: kept.collect(),
        }));
    }
    ops.push(Op::Delete(DeleteEntity::Node { graph: id, node }));
    ops
}

/// Removes a module of a Note Grid or Mod Grid with its cables. A Note Grid that ends
/// in the module passes its notes on unchanged instead.
pub(super) fn grid_module(grid: Grid<'_>, node: NodeId) -> Vec<Op> {
    let graph = grid.id();
    let mut edits: Vec<_> = match grid {
        Grid::Notes(notes) => (notes.edges.iter())
            .filter(|edge| edge.from == node || edge.to == node)
            .map(|edge| edge.id)
            .collect::<Vec<_>>(),
        Grid::Mod(grid) => (grid.edges.iter())
            .filter(|edge| edge.from.node == node || edge.to.node == node)
            .map(|edge| edge.id)
            .collect(),
    }
    .into_iter()
    .map(|edge| GridEdit::Disconnect { graph, edge })
    .collect();
    if matches!(grid, Grid::Notes(notes) if notes.output == NoteGridOutput::Node(node)) {
        edits.push(GridEdit::Output {
            graph,
            output: NoteGridOutput::Source,
        });
    }
    edits.push(GridEdit::Remove { graph, node });
    edits.into_iter().map(Op::Grid).collect()
}

/// Removes a sample that no sample map uses.
pub(super) fn sample(snapshot: &ProjectSnapshot, id: SampleId) -> Result<Op, Error> {
    let maps = snapshot.document().data().sampling.maps().iter();
    let users = maps.filter(|map| map.zones().iter().any(|zone| zone.sample() == id));
    unused(
        "sample",
        "the sample maps",
        users.map(|map| map.name().to_owned()),
        "Remove its zones or the maps first",
    )?;
    Ok(Op::Delete(DeleteEntity::Sample(id)))
}

/// Removes a sample map that no Sampler plays. Its samples stay.
pub(super) fn sample_map(snapshot: &ProjectSnapshot, id: SampleMapId) -> Result<Op, Error> {
    let instruments = snapshot.document().data().instruments.iter();
    let users = instruments.filter(|instrument| {
        let nodes = &instrument.patch.graph.nodes;
        (nodes.iter().chain(&instrument.channel.inserts.nodes)).any(
            |node| matches!(&node.definition, NodeDefinition::Sampler(sampler) if sampler.map == id),
        )
    });
    unused(
        "sample map",
        "a Sampler in",
        users.map(|instrument| instrument.name.clone()),
        "Remove that instrument first",
    )?;
    Ok(Op::Delete(DeleteEntity::SampleMap(id)))
}

/// Why the document kept something for a use that the edits above do not name.
pub(super) fn refusal(what: &str, error: &Error) -> String {
    if in_use(error) {
        format!(
            "This {what} is still used by automation, a Mod Grid or a sidechain. Remove that first."
        )
    } else {
        error.to_string()
    }
}

/// Refuses when anything uses the object, and names the first few.
fn unused(
    what: &str,
    where_: &str,
    users: impl Iterator<Item = String>,
    advice: &str,
) -> Result<(), Error> {
    let mut names: Vec<_> = users.collect();
    if names.is_empty() {
        return Ok(());
    }
    let more = names.len().saturating_sub(NAMES);
    names.truncate(NAMES);
    let mut list = names.join(", ");
    if more > 0 {
        list.push_str(&format!(" and {more} more"));
    }
    Err(format!("This {what} is used by {where_} {list}. {advice}.").into())
}

fn track_name(track: &Track) -> String {
    match track {
        Track::Instrument(track) => track.metadata.name.clone(),
        Track::Automation(track) => track.metadata.name.clone(),
    }
}
