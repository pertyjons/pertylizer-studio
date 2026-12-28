//! Lists the project targets of a workspace.
use super::*;

pub(super) fn rows_for(
    data: &ProjectCandidate,
    view: Workspace,
    only: Option<Object>,
) -> Vec<Item> {
    let mut rows = Vec::new();
    let mut push = |target, caption| rows.push(Item { target, caption });
    match view {
        Workspace::Arrangement => {
            for placement in &data.placements {
                if let Placement::Pattern(p) = placement
                    && only.is_none_or(|id| id == Object::Placement(p.id))
                {
                    push(
                        Object::Placement(p.id),
                        format!(
                            "Placement {} · Track {} → Pattern {}",
                            p.id.as_u64(),
                            p.track.as_u64(),
                            p.pattern.as_u64()
                        ),
                    );
                }
            }
        }
        Workspace::Patterns => {
            for p in &data.patterns {
                push(
                    Object::Pattern(p.id),
                    format!(
                        "Pattern {} · {} · {} {}",
                        p.id.as_u64(),
                        p.name,
                        p.notes.len(),
                        if p.notes.len() == 1 { "note" } else { "notes" }
                    ),
                );
            }
        }
        Workspace::Notes => {
            let mut bound = std::collections::BTreeSet::new();
            let name = |id| {
                let grid = data.note_graphs.iter().find(|grid| grid.id == id);
                grid.map_or_else(String::new, |grid| format!(" · {}", grid.name))
            };
            for p in &data.patterns {
                let mut binding = |note: Option<NoteId>, graph: GraphId| {
                    bound.insert(graph);
                    if only.is_some_and(|id| id != Object::NoteFx(p.id, note, graph)) {
                        return;
                    }
                    let owner = note.map_or_else(
                        || "Pattern FX".to_owned(),
                        |id| format!("Note {} FX", id.as_u64()),
                    );
                    push(
                        Object::NoteFx(p.id, note, graph),
                        format!(
                            "Pattern {} · {owner} → Graph {}{}",
                            p.id.as_u64(),
                            graph.as_u64(),
                            name(graph)
                        ),
                    );
                };
                if let Some(graph) = p.note_graph {
                    binding(None, graph);
                }
                for note in &p.notes {
                    if let Some(graph) = note.note_graph {
                        binding(Some(note.id), graph);
                    }
                }
            }
            for grid in &data.note_graphs {
                if !bound.contains(&grid.id)
                    && only.is_none_or(|o| o == Object::UnboundGrid(grid.id))
                {
                    push(
                        Object::UnboundGrid(grid.id),
                        format!("{} · Unbound", grid.name),
                    );
                }
            }
        }
        Workspace::Mixer => {
            for track in &data.tracks {
                use perty_project::document::Track;
                if only.is_some_and(|id| id != Object::Track(track.id())) {
                    continue;
                }
                // An automation track has no strip.
                let Track::Instrument(instrument) = track else {
                    continue;
                };
                let name = &instrument.metadata.name;
                push(
                    Object::Track(track.id()),
                    format!("Track {} · {name}", track.id().as_u64()),
                );
            }
            for bus in &data.returns {
                let target = Object::Return(bus.id);
                if only.is_none_or(|id| id == target) {
                    push(
                        target,
                        format!("{} · {}", target.label(), bus.metadata.name),
                    );
                }
            }
            if only.is_none_or(|id| id == Object::Master) {
                push(Object::Master, Object::Master.label());
            }
        }
        Workspace::Modulation => {
            for grid in &data.mod_grids {
                let g = grid.data();
                if let Some(Object::Modulation(id, _)) = only
                    && id != g.id
                {
                    continue;
                }
                let mut tracks = std::collections::BTreeMap::new();
                if g.scope == ModGridScope::Track {
                    for track in &g.assigned_tracks {
                        *tracks.entry(*track).or_insert(0usize) += 1;
                    }
                }
                let name = format!("Grid {} · {}", g.id.as_u64(), g.name);
                if tracks.is_empty() {
                    let scope = if g.scope == ModGridScope::Global {
                        "Global"
                    } else {
                        "Unassigned"
                    };
                    push(Object::Modulation(g.id, None), format!("{name} · {scope}"));
                }
                for (track, count) in tracks {
                    push(
                        Object::Modulation(g.id, Some(track)),
                        format!("{name} · Track {} × {count}", track.as_u64()),
                    );
                }
            }
        }
        _ => {}
    }
    rows
}
