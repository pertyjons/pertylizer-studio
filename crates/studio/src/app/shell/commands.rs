//! Runtime-wide shortcuts dispatch to the currently mounted document.
use crate::app::{
    Session,
    workspace::{Editor, Visit},
};
use crate::console::Level;
use crate::document::Error;
use pert_ui::{CommandId, CommandScope, KeyChord, MenuItem, prelude::*};
use perty_project::authoring::operations::HistoryDirection::{self, Redo, Undo};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

impl Session {
    fn available(&self, direction: HistoryDirection) -> Result<bool, RuntimeError> {
        let song = self.owner.borrow();
        match direction {
            Undo => song.core.history_position().map(|pos| pos.get() > 0),
            Redo => song.can_redo(),
        }
        .map_err(crate::document::app_error)
    }
    fn edit(&self, ui: &mut Runtime, direction: HistoryDirection) -> Result<Option<String>, Error> {
        let step = |direction| -> Result<_, Error> {
            let mut song = self.owner.borrow_mut();
            let old = song.core.snapshot();
            song.core
                .change_history(old.revision().expected(), direction)?;
            if song.core.snapshot().revision() == old.revision() {
                return Err("No history step available".into());
            }
            Ok(old)
        };
        let project = |ui: &mut Runtime,
                       old: &perty_project::authoring::revision::ProjectSnapshot|
         -> Result<(), Error> {
            self.projection.project_history(ui, &self.owner, old)?;
            if old.document().data().sampling
                != self
                    .owner
                    .borrow()
                    .core
                    .snapshot()
                    .document()
                    .data()
                    .sampling
            {
                self.samples.refresh(ui)?;
            }
            self.nav.grids.history(ui, old)
        };
        let old = step(direction)?;
        if let Err(error) = project(ui, &old) {
            let recovery = match direction {
                Undo => step(Redo),
                Redo => {
                    let prior = self.owner.borrow().core.snapshot();
                    crate::song::restore(&mut self.owner.borrow_mut(), prior.revision())
                        .map(|()| prior)
                }
            }
            .and_then(|prior| project(ui, &prior));
            if let Err(repair) = recovery {
                return Err(format!("{error}. History recovery failed: {repair}").into());
            }
            return Err(error);
        }
        if let Err(error) = self.projection.warn_script(&old) {
            return Ok(Some(format!(
                "History applied. Could not update Script feedback: {error}"
            )));
        }
        Ok(None)
    }
}

#[derive(Clone)]
pub(in crate::app) struct Commands {
    pub(in crate::app) preferences: Rc<crate::app::shell::preferences::Preferences>,
    pub(in crate::app) icons: Rc<crate::icons::Icons>,
    pub(in crate::app) console: crate::console::Console,
    current: Rc<RefCell<Weak<Session>>>,
    settings: CommandId,
    audio: CommandId,
    items: Vec<(&'static str, CommandId)>,
    previews: Vec<(&'static str, CommandId)>,
}

impl Commands {
    pub(in crate::app) fn new(ui: &mut Runtime) -> Result<Self, RuntimeError> {
        let console = crate::console::Console::new(ui);
        let current = Rc::new(RefCell::new(Weak::<Session>::new()));
        let preferences = super::preferences::Preferences::new(ui, console.clone())?;
        let data = preferences.clone();
        let active = current.clone();
        let settings = ui.register_command(
            "Preferences…",
            CommandScope::Application,
            vec![KeyChord::primary(',')],
            move |ui, context| {
                let active = active.clone();
                data.open_window(ui, context, false, move || {
                    active.borrow().upgrade().ok_or(RuntimeError::Unmounted)
                })
            },
        )?;
        let data = preferences.clone();
        let active = current.clone();
        let audio = ui.register_command(
            "Audio…",
            CommandScope::Application,
            vec![],
            move |ui, context| {
                let active = active.clone();
                data.open_window(ui, context, true, move || {
                    active.borrow().upgrade().ok_or(RuntimeError::Unmounted)
                })
            },
        )?;
        let mut items = Vec::new();
        for (key, name, chords, direction) in [
            ("undo", "Undo", vec![KeyChord::primary('z')], Undo),
            (
                "redo",
                "Redo",
                vec![KeyChord::primary('z').shifted(), KeyChord::primary('y')],
                Redo,
            ),
        ] {
            let active = current.clone();
            let log = console.clone();
            let id =
                ui.register_command(name, CommandScope::Application, chords, move |ui, _| {
                    let session = active.borrow().upgrade().ok_or(RuntimeError::Unmounted)?;
                    session.nav.status.set(String::new())?;
                    let (level, message) = match session.edit(ui, direction) {
                        Ok(None) => (Level::Info, format!("{name} completed")),
                        Ok(Some(warning)) => (Level::Warning, warning),
                        Err(error) => (Level::Error, format!("{name} failed: {error}")),
                    };
                    let notice = session.nav.status.get()?;
                    let outcome = if notice.is_empty() {
                        message
                    } else {
                        format!("{message} · {notice}")
                    };
                    session.nav.status.set(outcome.clone())?;
                    log.record(crate::console::Source::History, level, &outcome);
                    Ok(())
                })?;
            ui.set_command_icon(
                &id,
                Some(match direction {
                    Undo => pert_ui::Icon::Undo.into(),
                    Redo => pert_ui::Icon::Redo.into(),
                }),
            )?;
            let active = current.clone();
            let prefs = preferences.clone();
            ui.command_enabled(&id, move |_, context| {
                if prefs.is_settings(&context.window) {
                    return Ok(false);
                }
                active
                    .borrow()
                    .upgrade()
                    .map_or(Ok(false), |s| s.available(direction))
            })?;
            items.push((key, id));
        }
        for (key, name, chord, back) in [
            ("back", "Back", KeyChord::navigate_back(), true),
            ("forward", "Forward", KeyChord::navigate_forward(), false),
        ] {
            let active = current.clone();
            let id = ui.register_command(
                name,
                CommandScope::Application,
                vec![chord],
                move |ui, _| {
                    let session = active.borrow().upgrade().ok_or(RuntimeError::Unmounted)?;
                    let history = &session.nav.history;
                    let entry = if back {
                        history.back()?
                    } else {
                        history.forward()?
                    };
                    if let Some(entry) = entry {
                        session.nav.show(ui, *entry.value(), Visit::Replay)?;
                    }
                    Ok(())
                },
            )?;
            let icon = if back {
                pert_ui::Icon::Back
            } else {
                pert_ui::Icon::Forward
            };
            ui.set_command_icon(&id, Some(icon.into()))?;
            let active = current.clone();
            let prefs = preferences.clone();
            ui.command_enabled(&id, move |_, context| {
                if prefs.is_settings(&context.window) {
                    return Ok(false);
                }
                let Some(session) = active.borrow().upgrade() else {
                    return Ok(false);
                };
                let state = session.nav.history.state().get()?;
                Ok(if back {
                    state.can_go_back()
                } else {
                    state.can_go_forward()
                })
            })?;
            items.push((key, id));
        }
        let active = current.clone();
        let id = ui.register_command(
            "Command palette…",
            CommandScope::Application,
            vec![KeyChord::primary('p').shifted()],
            move |ui, context| {
                let session = active.borrow().upgrade().ok_or(RuntimeError::Unmounted)?;
                session.palette.open(ui, context)
            },
        )?;
        ui.set_command_icon(&id, Some(pert_ui::Icon::Search.into()))?;
        let prefs = preferences.clone();
        ui.command_enabled(&id, move |_, context| {
            Ok(!prefs.is_settings(&context.window))
        })?;
        items.push(("commands", id));
        let icons = crate::icons::Icons::register(ui)?;
        let mut previews = Vec::new();
        for editor in Editor::all() {
            let (key, name) = editor.destination();
            let active = current.clone();
            let id =
                ui.register_command(name, CommandScope::Application, vec![], move |ui, _| {
                    let session = active.borrow().upgrade().ok_or(RuntimeError::Unmounted)?;
                    session.nav.show(ui, editor, Visit::Open)
                })?;
            ui.set_command_icon(&id, Some(editor.icon(&icons).into()))?;
            previews.push((key, id));
        }
        Ok(Self {
            icons,
            preferences,
            settings,
            audio,
            console,
            current,
            items,
            previews,
        })
    }

    pub(in crate::app) fn session(&self) -> Result<Rc<Session>, RuntimeError> {
        self.current
            .borrow()
            .upgrade()
            .ok_or(RuntimeError::Unmounted)
    }

    pub(in crate::app) fn attach(&self, session: &Rc<Session>) {
        // The old session can outlive its widgets during document replacement.
        if let Some(previous) = self.current.replace(Rc::downgrade(session)).upgrade() {
            previous.audition.cancel_input();
        }
    }

    pub(super) fn settings_item(
        &self,
        ui: &Runtime,
        audio: bool,
    ) -> Result<MenuItem, RuntimeError> {
        let prefs = self.preferences.clone();
        MenuItem::command(
            ui,
            if audio { "audio" } else { "preferences" },
            if audio { &self.audio } else { &self.settings },
            move |cx, receipt| {
                let prefs = prefs.clone();
                cx.defer(move |_| {
                    if !matches!(
                        receipt.status(),
                        pert_ui::CommandStatus::Finished(Ok(pert_ui::CommandOutcome::Invoked))
                    ) {
                        prefs.warning(&format!("Preferences unavailable: {:?}", receipt.status()));
                    }
                    Ok(())
                })?;
                Ok(())
            },
        )
    }

    pub(in crate::app) fn menu(&self, ui: &Runtime) -> Result<Vec<MenuItem>, RuntimeError> {
        self.rows(ui, &self.items)
    }
    pub(in crate::app) fn previews(&self, ui: &Runtime) -> Result<Vec<MenuItem>, RuntimeError> {
        self.rows(ui, &self.previews)
    }
    fn rows(
        &self,
        ui: &Runtime,
        items: &[(&str, CommandId)],
    ) -> Result<Vec<MenuItem>, RuntimeError> {
        items
            .iter()
            .map(|(key, id)| {
                let active = self.current.clone();
                let name = ui.command_name(id)?.to_owned();
                MenuItem::command(ui, *key, id, move |cx, receipt| {
                    let active = active.clone();
                    let name = name.clone();
                    cx.defer(move |_| {
                        if let Some(session) = active.borrow().upgrade() {
                            match receipt.status() {
                                pert_ui::CommandStatus::Finished(Ok(
                                    pert_ui::CommandOutcome::Invoked,
                                )) => {}
                                pert_ui::CommandStatus::Finished(Err(error)) => {
                                    session.nav.status.set(format!("{name} failed: {error}"))?
                                }
                                _ => session.nav.status.set(format!("{name} unavailable"))?,
                            }
                        }
                        Ok(())
                    })?;
                    Ok(())
                })
            })
            .collect()
    }
}
