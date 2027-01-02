//! Each workspace follows its own selection. Pinned targets keep IDs only.
mod list;
mod note_fx;
mod notes;
mod objects;
mod references;
pub(in crate::app) use notes::position;
#[cfg(test)]
pub(in crate::app) use objects::modulators::grids;

use super::*;
use crate::components::status::Message;
use crate::console::EditorStatus;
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
    automation::SongTick,
    identity::{PlacementId, SectionId, TrackId},
};
use std::rc::Rc;

#[derive(Clone, PartialEq, Eq)]
enum Target {
    Pattern(PatternId),
    Notes(PatternId, BTreeSet<NoteId>),
    /// Notes of this many patterns, which the inspector does not change.
    Several(usize),
    Clip(PlacementId),
    Section(SectionId),
    /// The tempo or the meter that begins there.
    Change(Kind, SongTick),
    Strip(StripId),
    Master,
}

impl Target {
    fn change(chosen: Option<&Self>, kind: Kind) -> Option<SongTick> {
        match chosen {
            Some(Self::Change(own, at)) if *own == kind => Some(*at),
            _ => None,
        }
    }
}

/// What changes along the song, apart from its parts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Kind {
    Tempo,
    Meter,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tempo => "tempo",
            Self::Meter => "meter",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Tempo => "Tempo",
            Self::Meter => "Meter",
        }
    }

    /// The key of its page.
    pub fn page(self, at: SongTick) -> String {
        format!("{}-inspector-{}", self.name(), at.as_u64())
    }
}

#[derive(Clone)]
pub(in crate::app) struct Inspector {
    pub(in crate::app) controller: ToolWindowController,
    /// Whether one of the panels fills the editor.
    pub(super) maximized: Signal<bool>,
    pub(super) ghosts: references::Ghosts,
    pub(super) selection: Signal<Selection>,
    pub(super) tracker: Signal<bool>,
    /// The length of a row in Tracker, or none for that of the project.
    pub(super) rows: Signal<Option<TickSpan>>,
    pub(super) poly: Signal<bool>,
    pub(super) snap: Signal<TickSpan>,
    /// Whether the timeline selects the clip that plays.
    pub(in crate::app) follow_clips: Signal<bool>,
    /// The clips that the timeline has selected.
    pub(in crate::app) clips: Signal<BTreeSet<PlacementId>>,
    pub(in crate::app) transform: transform::Transform,
    /// The page of the note inspector, and how often another part of the editor chose it.
    page: Rc<std::cell::Cell<&'static str>>,
    pages: Signal<u32>,
    mode: Signal<Mode<Target>>,
    focus: Signal<Option<Target>>,
}

impl Inspector {
    pub(in crate::app) fn new(
        ui: &Runtime,
        session: &Session,
        tracker: Signal<bool>,
    ) -> Result<Self, RuntimeError> {
        Self::with(ui, session, tracker, ToolWindowController::new())
    }

    /// Changes one value of notes as the editor beside the panel would.
    fn change(
        &self,
        snapshot: &ProjectSnapshot,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
        value: super::properties::NoteValue,
    ) -> Result<Vec<Op>, Error> {
        let rows = super::tracker::rows(&self.tracker, &self.rows, snapshot)?;
        super::properties::changes(snapshot, pattern, ids, value, self.poly.get()?, rows)
    }

    /// With panels that another view can open.
    pub(super) fn with(
        ui: &Runtime,
        session: &Session,
        tracker: Signal<bool>,
        controller: ToolWindowController,
    ) -> Result<Self, RuntimeError> {
        let selection = ui.signal(None);
        Ok(Self {
            rows: ui.signal(None),
            transform: transform::Transform::new(
                ui,
                session.nav.status.sibling(ui),
                controller.expanded_binding(ui, "transform")?,
                selection.clone(),
            ),
            selection,
            ghosts: references::Ghosts::new(ui),
            controller,
            maximized: ui.signal(false),
            tracker,
            poly: ui.signal(true),
            snap: ui.signal(STEP),
            follow_clips: ui.signal(false),
            clips: ui.signal(BTreeSet::new()),
            page: Rc::new(std::cell::Cell::new("general")),
            pages: ui.signal(0),
            mode: ui.signal(Mode::Follow),
            focus: ui.signal(None),
        })
    }

    /// Opens a page of the note inspector. False if it is pinned to something else.
    pub(super) fn page(&self, key: &'static str) -> Result<bool, RuntimeError> {
        if let Mode::Pinned(target) = self.mode.get()?
            && self.focus.get()?.as_ref() != Some(&target)
        {
            return Ok(false);
        }
        self.page.set(key);
        self.pages.set(self.pages.get()?.wrapping_add(1))?;
        crate::components::panels::show(&self.controller, "inspector")?;
        Ok(true)
    }

    /// Notes of several patterns are selected. Tracker changes them, but not the panels.
    pub(super) fn several(&self, patterns: usize) -> Result<(), RuntimeError> {
        self.mark(None, &BTreeSet::new())?;
        self.transform.several.set(true)?;
        self.select(Target::Several(patterns))
    }

    /// Some of the selected notes are gone. The rest stay, and so does another subject.
    pub(super) fn keep(
        &self,
        pattern: PatternId,
        ids: &BTreeSet<NoteId>,
    ) -> Result<(), RuntimeError> {
        self.mark(Some(pattern), ids)?;
        if matches!(self.focus.get()?, Some(Target::Notes(id, _)) if id == pattern) {
            self.focus.set(Some(Target::Notes(pattern, ids.clone())))?;
        }
        Ok(())
    }

    /// No notes are selected. Another subject stays, without opening a collapsed panel.
    pub(super) fn unmark(&self) -> Result<(), RuntimeError> {
        self.mark(None, &BTreeSet::new())?;
        if let Some(Target::Notes(..) | Target::Several(_)) = self.focus.get()? {
            self.focus.set(None)?;
        }
        Ok(())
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
        self.transform.several.set(false)?;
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
    pub(in crate::app) fn section(&self, id: SectionId) -> Result<(), RuntimeError> {
        self.select(Target::Section(id))
    }
    /// The section that was chosen since the last clip, track or note.
    pub(in crate::app) fn section_signal(
        &self,
    ) -> Result<ReadSignal<Option<SectionId>>, RuntimeError> {
        self.focus.read_only().map(|focus| match focus {
            Some(Target::Section(id)) => Some(*id),
            _ => None,
        })
    }
    pub(in crate::app) fn chosen_section(&self) -> Result<Option<SectionId>, RuntimeError> {
        Ok(match self.focus.get()? {
            Some(Target::Section(id)) => Some(id),
            _ => None,
        })
    }
    /// Shows the tempo or the meter that begins at `at`.
    pub(in crate::app) fn choose_change(
        &self,
        kind: Kind,
        at: SongTick,
    ) -> Result<(), RuntimeError> {
        self.select(Target::Change(kind, at))
    }
    /// It has another place. Inspector shows it there, also when it is pinned.
    pub(in crate::app) fn change_moved(
        &self,
        kind: Kind,
        from: SongTick,
        to: SongTick,
    ) -> Result<(), RuntimeError> {
        if self.mode.get()? == Mode::Pinned(Target::Change(kind, from)) {
            self.mode.set(Mode::Pinned(Target::Change(kind, to)))?;
        }
        self.choose_change(kind, to)
    }
    /// The place of the one that was chosen since the last clip, track or note.
    pub(in crate::app) fn change_signal(
        &self,
        kind: Kind,
    ) -> Result<ReadSignal<Option<SongTick>>, RuntimeError> {
        (self.focus.read_only()).map(move |focus| Target::change(focus.as_ref(), kind))
    }
    pub(in crate::app) fn chosen_change(
        &self,
        kind: Kind,
    ) -> Result<Option<SongTick>, RuntimeError> {
        Ok(Target::change(self.focus.get()?.as_ref(), kind))
    }
    /// No section, tempo or meter is chosen. Another subject stays.
    pub(in crate::app) fn leave_mark(&self) -> Result<(), RuntimeError> {
        if let Some(Target::Section(_) | Target::Change(..)) = self.focus.get()? {
            self.focus.set(None)?;
        }
        Ok(())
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
        message: &EditorStatus,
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
                    Some(
                        Target::Strip(_)
                        | Target::Section(_)
                        | Target::Change(..)
                        | Target::Several(_),
                    ) => focus.clone(),
                    Some(Target::Clip(_)) if placement.is_some() => placement.map(Target::Clip),
                    _ => pattern.map(Target::Pattern),
                }
            },
        )?;
        let empty = "Select a pattern, note, clip, section, tempo, meter or track.";
        self.showing(ui, session, message, shown, empty, Workspace::Arrangement)
    }

    /// The inspector of the Mixer.
    pub(in crate::app) fn strip_window(
        &self,
        ui: &Runtime,
        session: &Session,
        message: &EditorStatus,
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
        message: &EditorStatus,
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
        let source = ReadSignal::combine((&source, &self.pages.read_only()), |(shown, pages)| {
            (shown.clone(), *pages)
        })?;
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
        let body = Dynamic::new(source, move |cx, (state, _)| {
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
                Target::Pattern(id) => form.pattern(cx, &snapshot, *id, &desk),
                Target::Clip(id) => form.clip(cx, &snapshot, *id),
                Target::Section(id) => form.section(cx, &snapshot, *id),
                Target::Change(Kind::Tempo, at) => form.tempo(cx, &snapshot, *at),
                Target::Change(Kind::Meter, at) => form.meter(cx, &snapshot, *at),
                Target::Strip(id) => form.strip(cx, &snapshot, *id, &desk),
                Target::Master => form.master(cx, &snapshot, &desk),
                Target::Several(count) => {
                    return crate::components::panels::inspector::empty(&format!(
                        "Notes of {count} patterns are selected. Select notes of one pattern to change them here."
                    ));
                }
                Target::Notes(id, notes) => form.notes(cx, &snapshot, *id, notes, &desk),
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
    message: EditorStatus,
    inspector: Inspector,
    objects: crate::app::shell::objects::Browser,
}

/// What some pages need beside the form.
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
        self.commit(edit, |ops| {
            self.owner.borrow_mut().apply_all(AtomicEdit::new(ops))
        })
    }

    /// Makes the edit with `apply`, unless there is nothing to do. False if it was refused.
    fn commit(
        &self,
        edit: impl FnOnce(&ProjectSnapshot) -> Edits,
        apply: impl FnOnce(Vec<Op>) -> Result<(), Error>,
    ) -> Result<bool, RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let result = if snapshot.revision() == self.revision {
            edit(&snapshot).and_then(|ops| {
                if ops.is_empty() {
                    return Ok(());
                }
                apply(ops)
            })
        } else {
            Err("Project changed. Edit the current value again".into())
        };
        match result {
            Ok(()) => {
                self.message.set(Message::default())?;
                Ok(true)
            }
            Err(error) => {
                self.message.set(Message::error(error))?;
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
        self.text_then(ui, key, label, initial, edit, |_| Ok(()))
    }

    /// The same, with something to tell or do when the text was accepted.
    fn text_then(
        &self,
        ui: &impl StateOwner,
        key: &'static str,
        label: &'static str,
        initial: String,
        edit: impl Fn(&ProjectSnapshot, &str) -> Edits + 'static,
        then: impl Fn(&Self) -> Result<(), RuntimeError> + 'static,
    ) -> Property {
        let signal = ui.signal(initial.clone());
        let form = self.clone();
        let field = TextField::new(signal.clone())
            .normalize(Ok)
            .on_save(move |_, value| {
                if form.save(|s| edit(s, value))? {
                    then(&form)
                } else {
                    signal.set(initial.clone())
                }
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
