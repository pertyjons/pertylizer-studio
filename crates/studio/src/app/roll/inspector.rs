//! Each workspace follows its own selection. Pinned targets keep IDs only.
mod list;
mod notes;
mod objects;
mod references;
pub(in crate::app) use notes::position;
#[cfg(test)]
pub(in crate::app) use objects::modulators::grids;

use super::*;
use crate::{
    app::{curves::Subject, mixer::strips::StripId},
    components::toolbar,
};
use crate::{
    components::panels::inspector::{Mode, mode_menu, page, titled, window},
    document::Error,
};
use pert_ui::{
    Dynamic, Icon, Property, PropertyGrid, StateOwner, Tabs, TextField, ToolEdge, ToolWindow,
    ToolWindowController,
};
use perty_project::{
    authoring::{operations::AtomicEdit, revision::ProjectSnapshot},
    identity::{PlacementId, TrackId},
};
use std::rc::Rc;

#[derive(Clone, PartialEq, Eq)]
enum Target {
    Pattern(PatternId),
    Notes(PatternId, BTreeSet<NoteId>),
    Clip(PlacementId),
    Strip(StripId),
    Master,
}

#[derive(Clone)]
pub(in crate::app) struct Inspector {
    pub(in crate::app) controller: ToolWindowController,
    pub(super) ghosts: references::Ghosts,
    pub(super) selection: Signal<Selection>,
    pub(super) tracker: Signal<bool>,
    pub(super) poly: Signal<bool>,
    pub(super) snap: Signal<TickSpan>,
    pub(in crate::app) transform: transform::Transform,
    mode: Signal<Mode<Target>>,
    focus: Signal<Option<Target>>,
}

impl Inspector {
    pub(in crate::app) fn new(ui: &Runtime, tracker: Signal<bool>) -> Result<Self, RuntimeError> {
        let controller = ToolWindowController::new();
        let selection = ui.signal(None);
        Ok(Self {
            transform: transform::Transform::new(
                ui,
                controller.expanded_binding(ui, "transform")?,
                selection.clone(),
            ),
            selection,
            ghosts: references::Ghosts::new(ui),
            controller,
            tracker,
            poly: ui.signal(true),
            snap: ui.signal(STEP),
            mode: ui.signal(Mode::Follow),
            focus: ui.signal(None),
        })
    }

    pub(in crate::app) fn details_open(
        &self,
        ui: &Runtime,
    ) -> Result<ReadSignal<bool>, RuntimeError> {
        let mut open = self.transform.open.clone();
        for key in [
            "inspector",
            "record-panel",
            "note-list",
            "ghost-notes",
            "occurrences",
        ] {
            open = ReadSignal::combine(
                (&open, &self.controller.expanded_binding(ui, key)?),
                |(a, b)| *a || *b,
            )?;
        }
        Ok(open)
    }

    pub(super) fn mark(
        &self,
        pattern: Option<PatternId>,
        ids: &BTreeSet<NoteId>,
    ) -> Result<(), RuntimeError> {
        let next = pattern
            .filter(|_| !ids.is_empty())
            .map(|p| (p, std::rc::Rc::new(ids.clone())));
        if self.selection.get()? != next {
            self.transform.cancel()?;
            self.selection.set(next)?;
        }
        Ok(())
    }

    fn select(&self, target: Target) -> Result<(), RuntimeError> {
        let target = Some(target);
        if self.focus.get()? != target {
            self.focus.set(target)?;
        }
        if self.mode.get()? == Mode::AutoOpen && !self.transform.open.get()? {
            self.controller.expand("inspector")?;
        }
        Ok(())
    }

    /// What the Arrangement edits: a track that was chosen since the last clip, or else
    /// the selected clip.
    pub(in crate::app) fn subject(
        &self,
        objects: &crate::app::shell::objects::Browser,
    ) -> Result<ReadSignal<Subject>, RuntimeError> {
        ReadSignal::combine(
            (
                &self.focus.read_only(),
                &objects.track(),
                &objects.placement()?,
            ),
            |(focus, track, placement)| Subject::Arrangement {
                track: match focus {
                    Some(Target::Strip(StripId::Track(id))) => track.filter(|track| track == id),
                    _ => None,
                },
                placement: *placement,
            },
        )
    }

    pub(in crate::app) fn clip(&self, id: PlacementId) -> Result<(), RuntimeError> {
        self.select(Target::Clip(id))
    }
    /// Shows a track, which the Arrangement then edits instead of the selected clip.
    pub(in crate::app) fn track(
        &self,
        objects: &crate::app::shell::objects::Browser,
        id: TrackId,
    ) -> Result<(), RuntimeError> {
        objects.choose_track(id)?;
        self.strip(StripId::Track(id))
    }
    pub(in crate::app) fn master(&self) -> Result<(), RuntimeError> {
        self.select(Target::Master)
    }
    pub(in crate::app) fn strip(&self, id: StripId) -> Result<(), RuntimeError> {
        self.select(Target::Strip(id))
    }
    pub(in crate::app) fn pattern(&self, id: PatternId) -> Result<(), RuntimeError> {
        self.select(Target::Pattern(id))
    }
    pub(super) fn notes(
        &self,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
    ) -> Result<(), RuntimeError> {
        self.mark(Some(pattern), ids)?;
        if ids.is_empty() {
            // Return to the pattern without opening a collapsed panel.
            self.focus.set(None)
        } else {
            self.select(Target::Notes(pattern, ids.clone()))
        }
    }

    pub(super) fn window(
        &self,
        ui: &Runtime,
        session: &Session,
        message: &Signal<String>,
    ) -> Result<ToolWindow, RuntimeError> {
        let objects = session.nav.objects.clone();
        let shown = ReadSignal::combine(
            (
                &self.mode.read_only(),
                &self.focus.read_only(),
                &objects.pattern()?,
                &objects.placement()?,
            ),
            |(mode, focus, pattern, placement)| {
                if let Mode::Pinned(id) = mode {
                    return Some(id.clone());
                }
                match focus {
                    Some(Target::Notes(id, _)) if Some(*id) == *pattern => focus.clone(),
                    Some(Target::Strip(_)) => focus.clone(),
                    Some(Target::Clip(_)) if placement.is_some() => placement.map(Target::Clip),
                    _ => pattern.map(Target::Pattern),
                }
            },
        )?;
        let empty = "Select a pattern, note, clip or track.";
        self.showing(ui, session, message, shown, empty, Workspace::Arrangement)
    }

    /// The inspector of the Mixer.
    pub(in crate::app) fn strip_window(
        &self,
        ui: &Runtime,
        session: &Session,
        message: &Signal<String>,
    ) -> Result<ToolWindow, RuntimeError> {
        let shown = ReadSignal::combine(
            (
                &self.mode.read_only(),
                &session.nav.objects.strip()?,
                &session.nav.objects.master_selected()?,
            ),
            |(mode, strip, master)| match mode {
                Mode::Pinned(id) => Some(id.clone()),
                _ if *master => Some(Target::Master),
                _ => strip.map(Target::Strip),
            },
        )?;
        self.showing(
            ui,
            session,
            message,
            shown,
            "Select a track, return or master.",
            Workspace::Mixer,
        )
    }

    fn showing(
        &self,
        ui: &Runtime,
        session: &Session,
        message: &Signal<String>,
        shown: ReadSignal<Option<Target>>,
        empty: &'static str,
        home: Workspace,
    ) -> Result<ToolWindow, RuntimeError> {
        let objects = session.nav.objects.clone();
        let actions = mode_menu(&session.nav.icons, &self.mode, shown.clone())?;
        let source = crate::components::panels::inspector::visible(
            ui,
            &self.controller,
            &shown,
            &objects.revision(),
        )?;
        let owner = session.owner.clone();
        let inspector = self.clone();
        let message = message.clone();
        let desk = Desk {
            mixer: session.mixer.clone(),
            levels: session.audition.meters(),
            views: session.views(),
            nav: session.nav.clone(),
            home,
        };
        let body = Dynamic::new(source, move |cx, state| {
            let Some((target, revision)) = state else {
                return crate::components::panels::inspector::empty(empty);
            };
            let snapshot = owner.borrow().core.snapshot();
            let form = Form {
                owner: owner.clone(),
                revision: *revision,
                message: message.clone(),
                inspector: inspector.clone(),
                objects: objects.clone(),
            };
            let result = match target {
                Target::Pattern(id) => form.pattern(cx, &snapshot, *id),
                Target::Clip(id) => form.clip(cx, &snapshot, *id),
                Target::Strip(id) => form.strip(cx, &snapshot, *id, &desk),
                Target::Master => form.master(cx, &snapshot, &desk),
                Target::Notes(id, notes) => form.notes(cx, &snapshot, *id, notes),
            };
            result.unwrap_or_else(|e| Label::new(e.to_string()).key("unavailable"))
        });
        Ok(window(
            &session.nav.icons,
            body.key("music-inspector"),
            actions,
        ))
    }
}

#[derive(Clone)]
struct Form {
    owner: SongOwner,
    revision: ProjectRevision,
    message: Signal<String>,
    inspector: Inspector,
    objects: crate::app::shell::objects::Browser,
}

/// What the pages of a strip need beside the form.
struct Desk {
    mixer: Rc<crate::app::mixer::Mixer>,
    levels: ReadSignal<Option<Rc<crate::app::playback::MeterWindow>>>,
    views: crate::app::shell::views::Views,
    nav: crate::app::workspace::Navigation,
    /// The view that the inspector belongs to.
    home: Workspace,
}

type Edits = Result<Vec<Op>, Error>;

impl Form {
    fn save(&self, edit: impl FnOnce(&ProjectSnapshot) -> Edits) -> Result<bool, RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let result = if snapshot.revision() == self.revision {
            edit(&snapshot).and_then(|ops| {
                if ops.is_empty() {
                    return Ok(());
                }
                self.owner.borrow_mut().apply_all(AtomicEdit::new(ops))
            })
        } else {
            Err("Project changed. Edit the current value again".into())
        };
        match result {
            Ok(()) => {
                self.message.set(String::new())?;
                Ok(true)
            }
            Err(error) => {
                self.message.set(error.to_string())?;
                Ok(false)
            }
        }
    }

    fn text(
        &self,
        ui: &impl StateOwner,
        key: &'static str,
        label: &'static str,
        initial: String,
        edit: impl Fn(&ProjectSnapshot, &str) -> Edits + 'static,
    ) -> Property {
        let signal = ui.signal(initial.clone());
        let form = self.clone();
        let field = TextField::new(signal.clone())
            .normalize(Ok)
            .on_save(move |_, value| {
                if !form.save(|s| edit(s, value))? {
                    signal.set(initial.clone())?;
                }
                Ok(())
            });
        Property::new(key, label, field.key(format!("music-{key}")))
    }

    fn toggle(
        &self,
        ui: &impl StateOwner,
        key: &'static str,
        tip: &'static str,
        label: &'static str,
        initial: bool,
        edit: impl Fn(&ProjectSnapshot, bool) -> Edits + 'static,
    ) -> Property {
        let signal = ui.signal(initial);
        let form = self.clone();
        let control = pert_ui::Toggle::new(signal.clone(), "").on_change(move |_, value| {
            if !form.save(|s| edit(s, value))? {
                signal.set(initial)?;
            }
            Ok(())
        });
        Property::new(
            key,
            label,
            toolbar::explained(&format!("music-{key}"), control, tip),
        )
    }
}

fn info(key: &'static str, label: &'static str, value: impl ToString) -> Property {
    Property::new(key, label, Label::new(value.to_string()).key("value"))
}

fn grid(rows: impl IntoIterator<Item = Property>) -> Element {
    PropertyGrid::new(rows).key("properties")
}
