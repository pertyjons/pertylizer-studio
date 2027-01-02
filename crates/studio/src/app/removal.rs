//! What goes together with something the user removes, and why it has to stay.
//!
//! The document refuses an edit that leaves a reference behind. These edits take along
//! what belongs to the removed object, and link to what keeps it.
use crate::{
    app::shell::bar_and_beat,
    components::status::{Message, Place},
    views::grid::Grid,
};
use perty_project::{
    authoring::{
        operations::{
            AutomationEdit, DeleteEntity, EditorEdit, GraphEdit, GridEdit, ProjectOperation as Op,
        },
        revision::ProjectSnapshot,
    },
    document::{ProjectCandidate, Track, Use},
    editor::EditorLayoutScope,
    graph::GraphDefinition,
    identity::{
        GraphId, InstrumentId, NodeId, PatternId, PersistentId, SampleId, SampleMapId, TrackId,
    },
    identity_table::EntityIdentity,
    mod_grid::ModGridScope,
    note_grid::NoteGridOutput,
    timeline::Placement,
};
use std::collections::BTreeSet;

/// How many links a message has.
const LINKS: usize = 3;

/// Removes a track with its clips and takes it out of the Mod Grids that run for it.
/// The clips' patterns stay.
pub(super) fn track(snapshot: &ProjectSnapshot, id: TrackId) -> Result<Vec<Op>, Message> {
    let data = snapshot.document().data();
    let along = ["placement.track", "mod_grid.assigned_track"];
    unused(data, "track", id, &along)?;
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
    Ok(ops)
}

/// Removes a pattern that no clip plays. Its Note Grids stay.
pub(super) fn pattern(snapshot: &ProjectSnapshot, id: PatternId) -> Result<Vec<Op>, Message> {
    let data = snapshot.document().data();
    let pattern = (data.patterns.iter().find(|p| p.id == id)).ok_or("Pattern removed")?;
    unused(data, "pattern", id, &[])?;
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
pub(super) fn instrument(snapshot: &ProjectSnapshot, id: InstrumentId) -> Result<Vec<Op>, Message> {
    let data = snapshot.document().data();
    let instance = (data.instruments.iter().find(|i| i.id == id)).ok_or("Instrument removed")?;
    // Clips of patterns let go of its modules below.
    let clips: BTreeSet<_> = (data.placements.iter())
        .filter(|clip| matches!(clip, Placement::Pattern(_)))
        .map(|clip| EntityIdentity::of(clip.id()))
        .collect();
    let uses = data.uses(id).map_err(Message::error)?;
    let others =
        (uses.iter()).filter(|found| found.field != "placement.node" || !clips.contains(&found.by));
    refuse(data, "instrument", others)?;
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

/// Removes a module of a patch graph with its cables and saved position. What names it
/// from outside its graph keeps it. `owner` is the instrument.
pub(super) fn module(
    data: &ProjectCandidate,
    graph: &GraphDefinition,
    owner: impl PersistentId,
    node: NodeId,
) -> Result<Vec<Op>, Message> {
    module_unused(data, owner, node)?;
    let mut ops = layout_removals(data, node);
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
    ops.push(Op::Delete(DeleteEntity::Node { graph: id, node }));
    Ok(ops)
}

/// Removes an effect from an ordered chain with its saved position. What names it from
/// outside the chain keeps it. `owner` is the instrument or bus.
pub(super) fn effect(
    data: &ProjectCandidate,
    chain: GraphId,
    owner: impl PersistentId,
    node: NodeId,
) -> Result<Vec<Op>, Message> {
    module_unused(data, owner, node)?;
    let mut ops = layout_removals(data, node);
    ops.push(Op::Delete(DeleteEntity::Node { graph: chain, node }));
    Ok(ops)
}

fn layout_removals(data: &ProjectCandidate, node: NodeId) -> Vec<Op> {
    (data.editor.layouts.iter())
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
        .collect()
}

/// Refuses while anything but a cable of its own graph uses the module.
fn module_unused(
    data: &ProjectCandidate,
    owner: impl PersistentId,
    node: NodeId,
) -> Result<(), Message> {
    let owner = EntityIdentity::of(owner);
    let uses = data.uses(node).map_err(Message::error)?;
    refuse(
        data,
        "module",
        uses.iter().filter(|found| found.by != owner),
    )?;
    // Cables and the order of effects go along. What a module looks up by itself stays.
    let within = |found: &Use| {
        ["mod_matrix.", "script."]
            .iter()
            .any(|part| found.field.starts_with(part))
    };
    if uses.iter().any(within) {
        return Err(
            "This module is used by a Mod Matrix or a Script beside it · Change that first".into(),
        );
    }
    Ok(())
}

/// Removes a module of a Note Grid or Mod Grid with its cables. A Note Grid that ends
/// in the module passes its notes on unchanged instead.
pub(super) fn grid_module(
    data: &ProjectCandidate,
    grid: Grid<'_>,
    node: NodeId,
) -> Result<Vec<Op>, Message> {
    let graph = grid.id();
    module_unused(data, graph, node)?;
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
    Ok(edits.into_iter().map(Op::Grid).collect())
}

/// Removes a sample that no sample map uses.
pub(super) fn sample(snapshot: &ProjectSnapshot, id: SampleId) -> Result<Op, Message> {
    unused(snapshot.document().data(), "sample", id, &[])?;
    Ok(Op::Delete(DeleteEntity::Sample(id)))
}

/// Removes a sample map that no Sampler plays. Its samples stay.
pub(super) fn sample_map(snapshot: &ProjectSnapshot, id: SampleMapId) -> Result<Op, Message> {
    unused(snapshot.document().data(), "sample map", id, &[])?;
    Ok(Op::Delete(DeleteEntity::SampleMap(id)))
}

/// Refuses while another part of the project uses the object. What the removal takes
/// along does not count, and is given by the names of its references.
pub(super) fn unused(
    data: &ProjectCandidate,
    what: &str,
    id: impl PersistentId,
    along: &[&str],
) -> Result<(), Message> {
    let uses = data.uses(id).map_err(Message::error)?;
    refuse(
        data,
        what,
        uses.iter().filter(|found| !along.contains(&found.field)),
    )
}

/// Links to the first few users, if there are any.
fn refuse<'a>(
    data: &ProjectCandidate,
    what: &str,
    uses: impl Iterator<Item = &'a Use>,
) -> Result<(), Message> {
    let mut users: Vec<EntityIdentity> = Vec::new();
    for found in uses {
        if !users.contains(&found.by) {
            users.push(found.by);
        }
    }
    if users.is_empty() {
        return Ok(());
    }
    let mut message = Message::warning(format!("This {what} is used by"));
    for user in users.iter().take(LINKS) {
        message = match place(data, *user) {
            (name, Some(place)) => message.link(name, place),
            (name, None) => message.text(name),
        };
    }
    let more = users.len().saturating_sub(LINKS);
    let advice = "· Change or remove that first";
    Err(message.text(if more > 0 {
        format!("and {more} more {advice}")
    } else {
        advice.to_owned()
    }))
}

/// What a part of the project is called in a message, and where a link to it goes.
fn place(data: &ProjectCandidate, id: EntityIdentity) -> (String, Option<Place>) {
    let track = |id| {
        let track = data.tracks.iter().find(|track| track.id() == id);
        track.map_or("a track", |track| match track {
            Track::Instrument(track) => &track.metadata.name,
            Track::Automation(track) => &track.metadata.name,
        })
    };
    let tracks = (data.tracks.iter()).map(|entry| {
        (
            EntityIdentity::of(entry.id()),
            format!("track {}", track(entry.id())),
            { matches!(entry, Track::Instrument(_)).then_some(Place::Track(entry.id())) },
        )
    });
    let bars = data.transport.bars();
    let clips = data.placements.iter().map(|entry| {
        let at = |start| bar_and_beat(&bars, start);
        let (name, place) = match entry {
            Placement::Pattern(clip) => (
                format!("clip on {} at {}", track(clip.track), at(clip.start)),
                Some(Place::Clip(clip.id)),
            ),
            Placement::Automation(clip) => (
                format!("automation on {} at {}", track(clip.track), at(clip.start)),
                None,
            ),
        };
        (EntityIdentity::of(entry.id()), name, place)
    });
    let instruments = data.instruments.iter().map(|entry| {
        let name = format!("instrument {}", entry.name);
        (
            EntityIdentity::of(entry.id),
            name,
            Some(Place::Instrument(entry.id)),
        )
    });
    let returns = data.returns.iter().map(|entry| {
        let name = format!("return {}", entry.metadata.name);
        (
            EntityIdentity::of(entry.id),
            name,
            Some(Place::Return(entry.id)),
        )
    });
    let grids = data.mod_grids.iter().map(|entry| {
        let grid = entry.data();
        let name = format!("Mod Grid {}", grid.name);
        (
            EntityIdentity::of(grid.id),
            name,
            Some(Place::ModGrid(grid.id)),
        )
    });
    let maps = data.sampling.maps().iter().map(|entry| {
        let name = format!("sample map {}", entry.name());
        (
            EntityIdentity::of(entry.id()),
            name,
            Some(Place::SampleMap(entry.id())),
        )
    });
    let lanes = data.automation.iter().map(|entry| {
        let name =
            "automation of the whole song (Arrangement → Automation → Master & returns)".to_owned();
        (EntityIdentity::of(entry.id), name, None)
    });
    let master = std::iter::once((
        EntityIdentity::of(data.master.id),
        "Master".to_owned(),
        None,
    ));
    (tracks.chain(clips).chain(instruments))
        .chain(returns)
        .chain(master)
        .chain(grids)
        .chain(maps)
        .chain(lanes)
        .find(|(found, ..)| *found == id)
        .map_or_else(|| (id.to_string(), None), |(_, name, place)| (name, place))
}
