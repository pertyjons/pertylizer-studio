//! Read-only project targets beside the illustrative editor surfaces.
mod browser;
mod rows;
use crate::app::{
    SongOwner,
    preview::Workspace,
    workspace::{Editor, Navigation, Visit},
};
pub(in crate::app) use browser::{Browser, Selected};
use pert_ui::prelude::*;
use perty_project::{
    document::ProjectCandidate,
    identity::{BusId, GraphId, NoteId, PatternId, PlacementId, TrackId},
    mod_grid::ModGridScope,
    timeline::Placement,
};
use rows::rows_for;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Object {
    Placement(PlacementId),
    Pattern(PatternId),
    UnboundGrid(GraphId),
    NoteFx(PatternId, Option<NoteId>, GraphId),
    Modulation(GraphId, Option<TrackId>),
    Track(TrackId),
    Return(BusId),
    Master,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    target: Object,
    caption: String,
}

impl Object {
    pub(in crate::app) fn grid(self) -> Option<GraphId> {
        match self {
            Self::NoteFx(_, _, id) | Self::UnboundGrid(id) | Self::Modulation(id, _) => Some(id),
            _ => None,
        }
    }

    pub(in crate::app) fn workspace(self) -> Workspace {
        match self {
            Self::Placement(..) => Workspace::Arrangement,
            Self::Pattern(_) => Workspace::Patterns,
            Self::UnboundGrid(_) | Self::NoteFx(..) => Workspace::Notes,
            Self::Modulation(..) => Workspace::Modulation,
            Self::Track(_) | Self::Return(_) | Self::Master => Workspace::Mixer,
        }
    }
    pub(in crate::app) fn label(self) -> String {
        match self {
            Self::Placement(id) => format!("Placement {}", id.as_u64()),
            Self::Pattern(id) => format!("Pattern {}", id.as_u64()),
            Self::Track(id) => format!("Track {}", id.as_u64()),
            Self::Master => "Master".to_owned(),
            Self::Return(id) => format!("Return {}", id.as_u64()),
            Self::UnboundGrid(id) => format!("Note Grid {}", id.as_u64()),
            Self::NoteFx(pattern, note, graph) => format!(
                "Pattern {}{} · Graph {}",
                pattern.as_u64(),
                note.map_or_else(String::new, |id| format!(" · Note {}", id.as_u64())),
                graph.as_u64()
            ),
            Self::Modulation(graph, track) => format!(
                "Grid {}{}",
                graph.as_u64(),
                track.map_or_else(String::new, |id| format!(" · Track {}", id.as_u64()))
            ),
        }
    }
    fn related(self) -> Self {
        match self {
            Self::NoteFx(pattern, ..) => Self::Pattern(pattern),
            Self::Modulation(_, Some(track)) => Self::Track(track),
            other => other,
        }
    }
}

// Follow a Note Grid across its first or last binding, never between owners. A Mod
// Grid belongs to the project, so it stays selected whichever tracks it has.
fn binding_transition(current: Object, rows: impl FnOnce() -> Vec<Item>) -> Option<Item> {
    let graph = current.grid()?;
    if matches!(current, Object::Modulation(..)) {
        return rows()
            .into_iter()
            .find(|row| row.target.grid() == Some(graph));
    }
    let unbound = |target| matches!(target, Object::UnboundGrid(_));
    let mut candidates = rows()
        .into_iter()
        .filter(|row| row.target.grid() == Some(graph) && unbound(row.target) != unbound(current));
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

fn inventory(data: &ProjectCandidate, view: Workspace) -> Vec<Item> {
    rows_for(data, view, None)
}

impl Navigation {
    fn open_related(&self, ui: &mut Runtime, view: Workspace) -> Result<(), RuntimeError> {
        let Some(source) = self.objects.current(view)? else {
            return self.show(ui, Editor::Preview(view.related()), Visit::Open);
        };
        if self.objects.select(source)?.is_none() {
            return self
                .status
                .set("The source object no longer exists.".into());
        }
        let target = match source {
            Object::Placement(id) => {
                let snapshot = self.objects.owner.borrow().core.snapshot();
                let Some(pattern) =
                    snapshot
                        .document()
                        .data()
                        .placements
                        .iter()
                        .find_map(|placement| match placement {
                            Placement::Pattern(p) if p.id == id => Some(p.pattern),
                            _ => None,
                        })
                else {
                    return self
                        .status
                        .set("The placement no longer has a pattern.".into());
                };
                Object::Pattern(pattern)
            }
            Object::Pattern(_) | Object::Track(_) => {
                let destination = if view == Workspace::Patterns {
                    Workspace::Notes
                } else {
                    Workspace::Modulation
                };
                let current = self.objects.current(destination)?;
                let Some(item) = self
                    .objects
                    .items(destination)
                    .into_iter()
                    .filter(|item| item.target.related() == source)
                    .min_by_key(|item| Some(item.target) != current)
                else {
                    return self.status.set(
                        if destination == Workspace::Notes {
                            "This pattern has no note processing."
                        } else {
                            "This track has no modulation grid."
                        }
                        .into(),
                    );
                };
                item.target
            }
            Object::Return(_) | Object::Master => {
                return self
                    .status
                    .set("Select a track to open its Mod Grid.".into());
            }
            Object::UnboundGrid(_) => {
                return self.status.set("This grid has no pattern binding.".into());
            }
            Object::Modulation(_, None) => {
                return self
                    .status
                    .set("This grid has no active track binding.".into());
            }
            _ => source.related(),
        };
        self.show(ui, Editor::Object(target), Visit::Follow(source))
    }
}

#[cfg(test)]
mod tests;
