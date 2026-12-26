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
use pert_ui::{
    PickChoice, PickItem, QuickPick, QuickPickController, ScrollArea, SelectableText, Tooltip,
    component::*,
};

#[derive(Clone, Copy, PartialEq)]
struct Destination {
    audio: bool,
    field: Option<&'static str>,
}
pub(super) struct Page {
    pub(super) progress: pert_ui::DialogController,
    phase: Signal<String>,
    stopping: Signal<bool>,
    shown: Signal<bool>,
    report: Signal<Option<crate::app::playback::calibration::Report>>,
    pending: Signal<Option<Destination>>,
    focus: std::cell::Cell<Option<&'static str>>,
    request: Signal<Output>,
    confirm: Signal<bool>,
    applied: Signal<String>,
    active: Signal<String>,
    available: Signal<String>,
}

impl Preferences {
    pub(super) fn navigate(
        &self,
        _ui: &Runtime,
        audio: bool,
        field: Option<&'static str>,
    ) -> Result<(), RuntimeError> {
        let slot = self.window.borrow();
        let Some(open) = slot.as_ref() else {
            return Ok(());
        };
        let page = &open.audio;
        if page.shown.get()? != audio {
            if self.audio.working.get()? {
                return self
                    .audio
                    .message
                    .set("Stop the audio operation before changing pages.".into());
            }
            if if audio {
                open.draft.dirty()?
            } else {
                page.dirty(self)?
            } {
                return page.pending.set(Some(Destination { audio, field }));
            }
        }
        page.pending.set(None)?;
        page.confirm.set(false)?;
        self.last_audio.set(audio);
        page.shown.set(audio)?;
        page.focus.set(field);

        Ok(())
    }
    pub(super) fn advance(&self, ui: &Runtime) -> Result<(), RuntimeError> {
        let next = self
            .window
            .borrow()
            .as_ref()
            .map(|open| open.audio.pending.get())
            .transpose()?
            .flatten();
        if let Some(next) = next {
            self.navigate(ui, next.audio, next.field)?;
        }
        Ok(())
    }
}
impl Page {
    pub(super) fn new(ui: &Runtime, prefs: &Preferences, audio: bool) -> Rc<Self> {
        prefs.last_audio.set(audio);
        Rc::new(Self {
            progress: pert_ui::DialogController::new(ui),
            phase: ui.signal(String::new()),
            stopping: ui.signal(false),
            shown: ui.signal(audio),
            report: ui.signal(None),
            pending: ui.signal(None),
            focus: Default::default(),
            request: ui.signal(prefs.audio.storage.borrow().applied.unwrap_or_default()),
            confirm: ui.signal(false),
            applied: ui.signal(String::new()),
            active: ui.signal(String::new()),
            available: ui.signal(String::new()),
        })
    }
    fn dirty(&self, prefs: &Preferences) -> Result<bool, RuntimeError> {
        Ok(self.request.get()? != prefs.audio.storage.borrow().applied.unwrap_or_default())
    }
    pub(super) fn update(
        &self,
        prefs: &Preferences,
        player: &Controller,
    ) -> Result<(), RuntimeError> {
        self.update_progress(prefs)?;
        if !self.shown.get()? {
            return Ok(());
        }
        let owner = &prefs.audio;
        let state = owner.storage.borrow();
        let label = state
            .applied
            .map_or_else(|| "Blocked".into(), Output::label);
        let path = state
            .path
            .as_ref()
            .map_or_else(|| "Session only".into(), |p| p.display().to_string());
        let recovery = if state.invalid {
            "Invalid or unreadable file. Retry reading or use for session. "
        } else {
            ""
        };
        self.applied
            .set(format!("Applied: {label}\n{recovery}{path}"))?;
        self.active.set(player.output_status())?;
        let request = self.request.get()?;
        self.available.set(if !owner.enabled.get()? {
            "Enable audio output to test or apply changes.".into()
        } else if let Some(list) = owner.choices.get()? {
            if list.contains(&request) {
                "Advertised combination. Apply checks the device.".into()
            } else {
                "Unavailable combination. Refresh or change the selection.".into()
            }
        } else {
            "Refresh devices to check advertised combinations.".into()
        })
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
        let change = |audio| {
            let prefs = prefs.clone();
            move |cx: &mut EventContext| {
                let prefs = prefs.clone();
                cx.defer(move |ui| prefs.navigate(ui, audio, None))?;
                Ok(())
            }
        };
        let stop = session.clone();
        let search = QuickPickController::new(ui);
        let picker = search.clone();
        let data = prefs.clone();
        let fields = [
            ("mode", "Appearance · Theme"),
            ("spacing", "Appearance · Density"),
            ("in", "Appearance · Zoom"),
            ("choose-interface", "Appearance · Interface font"),
            ("choose-monospace", "Appearance · Monospace font"),
            ("device", "Audio · Output device"),
            ("rate", "Audio · Sample rate"),
            ("period", "Audio · Buffer period"),
            ("test-audio", "Audio · Test sound"),
        ];
        let find = QuickPick::new(
            search,
            Button::new("Search…", move |_| {
                picker.open(fields.map(|(key, name)| PickItem::new(key, name)).to_vec())
            })
            .key("find"),
            move |cx, item| {
                if let Some((key, label)) = fields.into_iter().find(|(key, _)| *key == item.key) {
                    let data = data.clone();
                    cx.defer(move |ui| data.navigate(ui, label.starts_with("Audio"), Some(key)))?;
                }
                Ok(PickChoice::Done)
            },
        )
        .name("Search settings")
        .key("search");
        let actions = Row::new([
            Label::new("Settings")
                .style(pert_ui::TextStyle::Heading)
                .key("heading"),
            Button::new("Appearance", change(false)).key("show-appearance"),
            Button::new("Audio", change(true)).key("show-audio"),
            find,
            Button::new("Stop", move |_| stop()?.audition.output_changed()).key("stop"),
            Button::new("Panic", move |_| session()?.audition.stop()).key("panic"),
        ])
        .gap(6)
        .key("controls");
        let discard = prefs.clone();
        let stay = self.pending.clone();
        let prompt = pert_ui::View::new(
            Row::new([
                Label::new("Apply changes below or").key("question"),
                Button::new("Discard", move |cx| {
                    let prefs = discard.clone();
                    cx.defer(move |ui| {
                        if prefs.audio.working.get()? {
                            return Ok(());
                        }
                        if let Some(open) = prefs.window.borrow().as_ref() {
                            if open.audio.shown.get()? {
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
        let audio = self.fields(ui, prefs)?;
        let pages = Element::new(
            "pages",
            Pages {
                shown: self.shown.read_only(),
                audio: self.shown.get()?,
                children: vec![appearance, audio],
            },
        );
        let body = pert_ui::RegionLayout::new()
            .fixed()
            .top(Column::new([actions, prompt]).gap(4).key("header"))
            .center(pages)
            .key("settings-page");
        self.progress_dialog(body, prefs)
    }
}

struct Pages {
    shown: ReadSignal<bool>,
    audio: bool,
    children: Vec<Element>,
}
impl Component for Pages {
    fn take_children(&mut self) -> Vec<Element> {
        std::mem::take(&mut self.children)
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let audio = cx.read(&self.shown)?;
        if self.audio != audio {
            self.audio = audio;
            cx.request_layout();
        }
        Ok(())
    }
    fn child_visible(&self, key: &str) -> bool {
        (key == "audio") == self.audio
    }
}
