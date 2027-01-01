//! Settings navigation and the editable output request.
mod controls;
mod performance;
use super::*;
use crate::app::{
    Session,
    playback::{
        Controller,
        settings::{Endpoint, Output, Period, Rate},
    },
};
use crate::components::panels;
use pert_ui::{Property, PropertyGrid, ScrollArea, SelectableText, Tab, Tabs, View};

/// The output being edited, one signal for each choice.
struct Request {
    endpoint: Signal<Endpoint>,
    rate: Signal<Rate>,
    period: Signal<Period>,
}
impl Request {
    fn new(ui: &Runtime, output: Output) -> Self {
        Self {
            endpoint: ui.signal(output.endpoint),
            rate: ui.signal(output.rate),
            period: ui.signal(output.period),
        }
    }
    fn get(&self) -> Result<Output, RuntimeError> {
        self.read()?.get()
    }
    fn set(&self, output: Output) -> Result<(), RuntimeError> {
        self.endpoint.set(output.endpoint)?;
        self.rate.set(output.rate)?;
        self.period.set(output.period)
    }
    fn read(&self) -> Result<ReadSignal<Output>, RuntimeError> {
        ReadSignal::combine(
            (&self.endpoint, &self.rate, &self.period),
            |(endpoint, rate, period)| Output {
                endpoint: *endpoint,
                rate: *rate,
                period: *period,
            },
        )
    }
}

pub(super) struct Page {
    pub(super) progress: pert_ui::DialogController,
    phase: Signal<String>,
    stopping: Signal<bool>,
    report: Signal<Option<crate::app::playback::calibration::Report>>,
    /// The tab to open when the edits here are applied or discarded. True is Audio.
    pending: Signal<Option<bool>>,
    focus: std::cell::Cell<Option<&'static str>>,
    request: Request,
    confirm: Signal<bool>,
    /// The devices have been read since the dialog opened.
    scanned: std::cell::Cell<bool>,
    applied: Signal<Option<Output>>,
    /// The file cannot be read.
    invalid: Signal<bool>,
    replaceable: Signal<bool>,
    /// What is applied is not in the file.
    session: Signal<bool>,
    /// The last Apply could not write the file.
    failed: Signal<bool>,
    active: Signal<String>,
}

fn tab_key(audio: bool) -> &'static str {
    if audio { "audio" } else { "appearance" }
}

impl Preferences {
    pub(super) fn navigate(&self, ui: &mut Runtime, audio: bool) -> Result<(), RuntimeError> {
        let slot = self.window.borrow();
        let Some(open) = slot.as_ref() else {
            return Ok(());
        };
        let page = &open.audio;
        let tabs = ui
            .find_descendant(&open.root, "settings-tabs")?
            .ok_or(RuntimeError::Unmounted)?;
        let current = self.last_audio.get();
        let switching = current != audio;
        let busy = switching && self.audio.testing()?;
        let dirty = switching
            && !busy
            && if current {
                page.dirty(self)?
            } else {
                open.draft.dirty()?
            };
        // Tabs reports user selection after the change. Restore the current
        // tab while the user resolves a draft or an output operation.
        let target = if busy || dirty { current } else { audio };
        if !matches!(
            ui.reveal_child(&tabs, tab_key(target))?,
            pert_ui::ChildReveal::Changed | pert_ui::ChildReveal::AlreadyVisible
        ) {
            self.warning("Could not switch settings tabs.");
            return Ok(());
        }
        if busy {
            return self
                .audio
                .message
                .set("Stop the audio operation before changing tabs.".into());
        }
        if dirty {
            return page.pending.set(Some(audio));
        }
        page.pending.set(None)?;
        page.confirm.set(false)?;
        self.last_audio.set(audio);
        #[cfg(target_os = "linux")]
        if switching && audio {
            self.midi.refresh()?;
        }
        Ok(())
    }
    pub(super) fn advance(&self, ui: &mut Runtime) -> Result<(), RuntimeError> {
        let next = self
            .window
            .borrow()
            .as_ref()
            .map(|open| open.audio.pending.get())
            .transpose()?
            .flatten();
        if let Some(next) = next {
            self.navigate(ui, next)?;
        }
        Ok(())
    }
}
impl Page {
    pub(super) fn new(ui: &Runtime, prefs: &Preferences) -> Rc<Self> {
        let state = prefs.audio.storage.borrow();
        Rc::new(Self {
            progress: pert_ui::DialogController::new(ui),
            phase: ui.signal(String::new()),
            stopping: ui.signal(false),
            report: ui.signal(None),
            pending: ui.signal(None),
            focus: Default::default(),
            request: Request::new(ui, state.applied.unwrap_or_default()),
            confirm: ui.signal(false),
            scanned: Default::default(),
            applied: ui.signal(state.applied),
            invalid: ui.signal(state.invalid),
            replaceable: ui.signal(state.replaceable()),
            session: ui.signal(state.session),
            failed: ui.signal(false),
            active: ui.signal(String::new()),
        })
    }
    fn dirty(&self, prefs: &Preferences) -> Result<bool, RuntimeError> {
        Ok(self.request.get()? != prefs.audio.storage.borrow().applied.unwrap_or_default())
    }
    /// Shows what the owner of the settings holds now.
    fn follow(&self, prefs: &Preferences) -> Result<(), RuntimeError> {
        let state = prefs.audio.storage.borrow();
        self.applied.set(state.applied)?;
        self.replaceable.set(state.replaceable())?;
        self.session.set(state.session)?;
        self.invalid.set(state.invalid)
    }
    pub(super) fn update(
        &self,
        prefs: &Preferences,
        player: &Controller,
    ) -> Result<(), RuntimeError> {
        self.update_progress(prefs)?;
        self.follow(prefs)?;
        if prefs.last_audio.get() {
            self.active.set(player.output_status())?;
        }
        Ok(())
    }
    /// Reads the devices once, as soon as Audio shows and nothing uses the output.
    pub(super) fn scan(
        self: &Rc<Self>,
        prefs: &Rc<Preferences>,
        player: &Controller,
        cx: &mut EventContext,
    ) -> Result<(), RuntimeError> {
        if self.scanned.get()
            || !prefs.last_audio.get()
            || !prefs.audio.enabled.get()?
            || player.output_busy()?
        {
            return Ok(());
        }
        self.scanned.set(true);
        let (page, prefs) = (self.clone(), prefs.clone());
        cx.defer(move |ui| page.run(ui, &prefs, controls::Action::Refresh))?;
        Ok(())
    }
    pub(super) fn take_focus(&self) -> Option<&'static str> {
        self.focus.take()
    }
    pub(super) fn layout(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Rc<Preferences>,
        draft: &Rc<draft::Draft>,
        session: impl Fn() -> Result<Rc<Session>, RuntimeError> + Clone + 'static,
    ) -> Result<Element, RuntimeError> {
        let stop = session.clone();
        let title = Label::new("Settings")
            .style(pert_ui::TextStyle::Heading)
            .key("heading");
        let discard = prefs.clone();
        let stay = self.pending.clone();
        let prompt = View::new(
            Row::new([
                Label::new("Some changes are not applied.").key("question"),
                Button::new("Discard", move |cx| {
                    let prefs = discard.clone();
                    cx.defer(move |ui| {
                        if prefs.audio.testing()? {
                            return Ok(());
                        }
                        if let Some(open) = prefs.window.borrow().as_ref() {
                            if prefs.last_audio.get() {
                                open.audio.report.set(None)?;
                                open.audio.request.set(
                                    prefs.audio.storage.borrow().applied.unwrap_or_default(),
                                )?;
                            } else {
                                open.draft.discard(ui, &prefs)?;
                            }
                        }
                        prefs.advance(ui)
                    })?;
                    Ok(())
                })
                .key("discard"),
                Button::new("Stay", move |_| stay.set(None)).key("stay"),
            ])
            .gap(6)
            .key("options"),
        )
        .visible_signal(self.pending.map(Option::is_some)?)
        .key("unsaved");
        let appearance = pert_ui::RegionLayout::new()
            .fixed()
            .center(draft.page(ui, prefs)?)
            .bottom(draft.actions(prefs)?)
            .key("appearance");
        #[cfg(target_os = "linux")]
        let midi = prefs.midi.controls(ui, session.clone())?;
        #[cfg(not(target_os = "linux"))]
        let midi = panels::titled(
            "midi",
            "MIDI input",
            [Label::new("MIDI input requires Linux").key("midi-missing")],
        );
        let playback = Row::new([
            SelectableText::new(self.active.read_only())
                .key("active")
                .with_grow(1),
            Button::new("Stop playback", move |_| stop()?.audition.output_changed()).key("stop"),
            Button::new("Panic", move |_| session()?.audition.stop()).key("panic"),
        ])
        .gap(6)
        .align(pert_ui::Align::Center)
        .key("playback-controls");
        let playback = panels::inset(playback);
        let audio = self.fields(ui, prefs, playback, midi)?;
        let data = prefs.clone();
        let pages = Tabs::new([
            Tab::new(tab_key(false), "Appearance", appearance).fixed(),
            Tab::new(tab_key(true), "Audio", audio).fixed(),
        ])
        .selected(tab_key(prefs.last_audio.get()))
        .on_select(move |cx, change| {
            if change.origin == pert_ui::ChangeOrigin::User
                && let Some(key) = &change.selected
            {
                let audio = key == tab_key(true);
                let prefs = data.clone();
                cx.defer(move |ui| prefs.navigate(ui, audio))?;
            }
            Ok(())
        })
        .key("settings-tabs");
        let body = pert_ui::RegionLayout::new()
            .fixed()
            .top(Column::new([title, prompt]).gap(4).key("header"))
            .center(pages)
            .key("settings-page");
        self.progress_dialog(body, prefs)
    }
}
