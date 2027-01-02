//! The project browser and its selection per workspace.
use super::*;
use crate::components::status::Message;
use crate::{app::mixer::strips::StripId, components::toolbar};
use pert_ui::Icon;

#[derive(Clone)]
pub(in crate::app) struct Browser {
    pub(in crate::app) jump: Signal<Option<PlacementId>>,
    pub(in crate::app) owner: SongOwner,
    revision: Signal<perty_project::authoring::revision::ProjectRevision>,
    selections: Vec<(Workspace, Signal<Option<Item>>)>,
    /// The track chosen by itself in the Arrangement. It gives way as soon as another
    /// clip is selected, wherever that happens.
    track: Signal<Option<TrackId>>,
    /// A track that the Arrangement scrolls to.
    pub(in crate::app) reveal: Signal<Option<TrackId>>,
}

/// The selection of every view at one moment.
pub(in crate::app) struct Selected {
    objects: Vec<(Workspace, Option<Object>)>,
    track: Option<TrackId>,
}

impl Browser {
    pub(in crate::app) fn new(ui: &Runtime, owner: &SongOwner) -> Self {
        let snapshot = owner.borrow().core.snapshot();
        let selections = [
            Workspace::Arrangement,
            Workspace::Patterns,
            Workspace::Notes,
            Workspace::Modulation,
            Workspace::Mixer,
        ]
        .into_iter()
        .map(|view| {
            let first = inventory(snapshot.document().data(), view)
                .into_iter()
                .next();
            (view, ui.signal(first))
        })
        .collect();
        let revision = ui.signal(snapshot.revision());
        owner.borrow_mut().revision = Some(revision.read_only());
        Self {
            owner: owner.clone(),
            revision,
            jump: ui.signal(None),
            selections,
            track: ui.signal(None),
            reveal: ui.signal(None),
        }
    }
    // Retain only the signals. The document owns this callback and may be
    // mutably borrowed when it publishes a new immutable snapshot.
    pub(in crate::app) fn observer(
        &self,
        status: crate::console::EditorStatus,
    ) -> crate::document::SnapshotObserver {
        let revision = self.revision.clone();
        let selections = self.selections.clone();
        let track = self.track.clone();
        Box::new(move |snapshot| {
            let mut failure = revision.set(snapshot.revision()).err();
            // The last message describes an earlier edit.
            if let Err(error) = status.set(Message::default()) {
                failure.get_or_insert(error);
            }
            let tracks = &snapshot.document().data().tracks;
            let gone = |id: TrackId| !tracks.iter().any(|track| track.id() == id);
            if let Err(error) = track
                .get()
                .and_then(|chosen| match chosen.filter(|id| gone(*id)) {
                    Some(_) => track.set(None),
                    None => Ok(()),
                })
            {
                failure.get_or_insert(error);
            }
            let mut missing = Vec::new();
            for (view, signal) in &selections {
                let mut refresh = || -> Result<(), RuntimeError> {
                    let Some(current) = signal.get()? else {
                        return Ok(());
                    };
                    let item = rows_for(snapshot.document().data(), *view, Some(current.target))
                        .into_iter()
                        .find(|row| row.target == current.target)
                        .or_else(|| {
                            binding_transition(current.target, || {
                                inventory(snapshot.document().data(), *view)
                            })
                        });
                    let removed = item.is_none();
                    if removed && *view == Workspace::Arrangement {
                        track.set(None)?;
                    }
                    signal.set(item)?;
                    if removed {
                        missing.push(current.target.label());
                    }
                    Ok(())
                };
                if let Err(error) = refresh() {
                    failure.get_or_insert(error);
                }
            }
            if !missing.is_empty()
                && let Err(error) = status.set(Message::info(format!(
                    "Selection removed from the project · {}",
                    missing.join(", ")
                )))
            {
                failure.get_or_insert(error);
            }
            failure.map_or(Ok(()), Err)
        })
    }
    fn selection(&self, view: Workspace) -> Option<&Signal<Option<Item>>> {
        self.selections
            .iter()
            .find(|(v, _)| *v == view)
            .map(|(_, s)| s)
    }
    pub(in crate::app) fn revision(
        &self,
    ) -> ReadSignal<perty_project::authoring::revision::ProjectRevision> {
        self.revision.read_only()
    }
    pub(in crate::app) fn pattern(&self) -> Result<ReadSignal<Option<PatternId>>, RuntimeError> {
        self.selection(Workspace::Patterns)
            .ok_or(RuntimeError::Unmounted)?
            .map(|item| match item.as_ref().map(|i| i.target) {
                Some(Object::Pattern(id)) => Some(id),
                _ => None,
            })
    }
    pub(in crate::app) fn master_selected(&self) -> Result<ReadSignal<bool>, RuntimeError> {
        self.selection(Workspace::Mixer)
            .ok_or(RuntimeError::Unmounted)?
            .map(|item| {
                item.as_ref()
                    .is_some_and(|item| item.target == Object::Master)
            })
    }

    /// The strip selected in the Mixer. An automation track has none.
    pub(in crate::app) fn strip(&self) -> Result<ReadSignal<Option<StripId>>, RuntimeError> {
        self.selection(Workspace::Mixer)
            .ok_or(RuntimeError::Unmounted)?
            .map(|item| item.as_ref().and_then(|item| StripId::of(item.target)))
    }
    /// The item of a Mod Grid on `track`, or else its first one.
    pub(in crate::app) fn grid(&self, id: GraphId, track: Option<TrackId>) -> Option<Object> {
        let snapshot = self.owner.borrow().core.snapshot();
        let grids = &snapshot.document().data().mod_grids;
        let assigned = &(grids.iter().find(|grid| grid.data().id == id)?.data()).assigned_tracks;
        let items = self.items(Workspace::Modulation);
        (track.into_iter().chain(assigned.iter().copied()).map(Some))
            .chain([None])
            .map(|track| Object::Modulation(id, track))
            .find(|wanted| items.iter().any(|item| item.target == *wanted))
    }
    pub(in crate::app) fn clear_placement(&self) -> Result<(), RuntimeError> {
        self.put(Workspace::Arrangement, None)
    }
    pub(in crate::app) fn track(&self) -> ReadSignal<Option<TrackId>> {
        self.track.read_only()
    }
    pub(in crate::app) fn choose_track(&self, id: TrackId) -> Result<(), RuntimeError> {
        self.track.set(Some(id))
    }
    /// Changes the selection of a view that has one.
    fn put(&self, view: Workspace, item: Option<Item>) -> Result<(), RuntimeError> {
        let selection = self.selection(view).ok_or(RuntimeError::Unmounted)?;
        if view == Workspace::Arrangement
            && selection.get()?.map(|item| item.target) != item.as_ref().map(|item| item.target)
        {
            self.track.set(None)?;
        }
        selection.set(item)
    }
    pub(in crate::app) fn placement(
        &self,
    ) -> Result<ReadSignal<Option<PlacementId>>, RuntimeError> {
        self.selection(Workspace::Arrangement)
            .ok_or(RuntimeError::Unmounted)?
            .map(|item| match item.as_ref().map(|item| item.target) {
                Some(Object::Placement(id)) => Some(id),
                _ => None,
            })
    }
    pub(in crate::app) fn restore_selection(
        &self,
        view: Workspace,
        previous: Option<Object>,
    ) -> Result<(), RuntimeError> {
        let row = previous.and_then(|object| {
            self.items(view)
                .into_iter()
                .find(|item| item.target == object)
        });
        self.put(view, row)
    }
    /// What is selected in every view, to bring back when an edit is taken back.
    pub(in crate::app) fn selected(&self) -> Result<Selected, RuntimeError> {
        let objects = (self.selections.iter())
            .map(|(view, signal)| Ok((*view, signal.get()?.map(|item| item.target))))
            .collect::<Result<_, RuntimeError>>()?;
        Ok(Selected {
            objects,
            track: self.track.get()?,
        })
    }
    pub(in crate::app) fn restore(&self, selected: &Selected) -> Result<(), RuntimeError> {
        for (view, object) in &selected.objects {
            if self.current(*view)? != *object {
                self.restore_selection(*view, *object)?;
            }
        }
        self.track.set(selected.track)
    }
    pub(super) fn items(&self, view: Workspace) -> Vec<Item> {
        inventory(self.owner.borrow().core.snapshot().document().data(), view)
    }
    /// A Mod Grid as Mod Grid lists it.
    pub(in crate::app) fn mod_grid(&self, id: GraphId) -> Option<Object> {
        let mut items = self.items(Workspace::Modulation).into_iter();
        items.find_map(|item| (item.target.grid() == Some(id)).then_some(item.target))
    }
    pub(in crate::app) fn current(&self, view: Workspace) -> Result<Option<Object>, RuntimeError> {
        self.selection(view)
            .map_or(Ok(None), |s| Ok(s.get()?.map(|i| i.target)))
    }
    pub(in crate::app) fn select(&self, object: Object) -> Result<Option<String>, RuntimeError> {
        let view = object.workspace();
        let items = self.items(view);
        let item = items.into_iter().find(|item| item.target == object);
        if item.is_none() && object.grid().is_some() {
            return Ok(None);
        }
        let caption = item.as_ref().map(|i| i.caption.clone());
        if self.selection(view).is_some() {
            self.put(view, item)?;
        }
        Ok(caption)
    }

    /// Steps through the view's project objects and names the selected one.
    pub(in crate::app) fn navigator(
        &self,
        nav: &Navigation,
        view: Workspace,
    ) -> Result<Vec<Element>, RuntimeError> {
        let Some(selection) = self.selection(view) else {
            return Ok(Vec::new());
        };
        let label = selection.map(|item| {
            item.as_ref()
                .map_or_else(|| "Nothing selected".to_owned(), |i| i.caption.clone())
        })?;
        let what = match view {
            Workspace::Arrangement => "clip",
            Workspace::Patterns => "pattern",
            Workspace::Mixer => "strip",
            _ => "grid",
        };
        let step = |key, icon, name: &str, forward| {
            let nav = nav.clone();
            toolbar::action(
                key,
                icon,
                format!("{name} {what}"),
                format!("Select the {} {what}", name.to_lowercase()),
                true,
                move |cx| {
                    let nav = nav.clone();
                    cx.defer(move |ui| nav.step(ui, view, forward))?;
                    Ok(())
                },
            )
        };
        Ok(vec![
            step("previous-object", Icon::ChevronLeft, "Previous", false),
            step("next-object", Icon::ChevronRight, "Next", true),
            toolbar::caption("selection", label)?,
        ])
    }

    /// Opens what the selected object is connected to in another view.
    pub(in crate::app) fn related(&self, nav: &Navigation, view: Workspace) -> Element {
        let help = match view {
            Workspace::Patterns => "Open this pattern's Note Grid",
            Workspace::Mixer => "Open this track's Mod Grid",
            Workspace::Modulation => "Open this grid's track in the Mixer",
            Workspace::Notes => "Open this grid's pattern",
            _ => "Open this clip's pattern",
        };
        let icon = Editor::Preview(view.related()).icon(&nav.icons);
        let nav = nav.clone();
        toolbar::action("related-object", icon, help, help, true, move |cx| {
            let nav = nav.clone();
            cx.defer(move |ui| nav.open_related(ui, view))?;
            Ok(())
        })
    }
}

impl Navigation {
    /// Selects the neighbor of the current object, or wraps around.
    fn step(&self, ui: &mut Runtime, view: Workspace, forward: bool) -> Result<(), RuntimeError> {
        let current = self.objects.current(view)?;
        let items = self.objects.items(view);
        let Some(edge) = (if forward { items.first() } else { items.last() }) else {
            return (self.status).set(Message::info("No project objects in this editor."));
        };
        let next = items
            .iter()
            .position(|i| Some(i.target) == current)
            .and_then(|index| {
                if forward {
                    items.get(index + 1)
                } else {
                    index.checked_sub(1).and_then(|i| items.get(i))
                }
            })
            .unwrap_or(edge);
        let visit = if forward {
            Visit::Next
        } else {
            Visit::Previous
        };
        self.show(ui, Editor::Object(next.target), visit)
    }
}
