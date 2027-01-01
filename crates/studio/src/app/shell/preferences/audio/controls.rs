//! Draft validation, recovery and output controls.
use super::*;
use crate::app::playback::Operation;
use pert_ui::{Choice, ColorRole, Justify, Select};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Refresh,
    Calibrate,
    Recommend,
    Test,
    Apply,
    Ok,
    Session,
    Replace,
    Reload,
}
impl Page {
    pub(super) fn run(
        self: &Rc<Self>,
        ui: &mut Runtime,
        prefs: &Rc<Preferences>,
        action: Action,
    ) -> Result<(), RuntimeError> {
        let owner = &prefs.audio;
        if owner.working.get()? {
            return Ok(());
        }
        let (player, dialog) = {
            let slot = prefs.window.borrow();
            let Some(open) = slot.as_ref().filter(|open| Rc::ptr_eq(&open.audio, self)) else {
                return Ok(());
            };
            ((open.session)()?.audition.clone(), open.dialog.clone())
        };
        let request = self.request.get()?;
        let state = owner.storage.borrow().clone();
        if dialog.status().get()? != pert_ui::DialogStatus::Open {
            return Ok(());
        };
        match action {
            Action::Reload => {
                if player.output_busy()? {
                    return owner
                        .message
                        .set("Stop playback before reading audio preferences.".into());
                }
                self.confirm.set(false)?;
                self.report.set(None)?;
                let dirty = self.dirty(prefs)?;
                let warning = owner.storage.borrow_mut().reload();
                self.follow(prefs)?;
                if let Some(message) = warning {
                    return owner.message.set(message);
                }
                self.failed.set(false)?;
                if !dirty {
                    self.request
                        .set(owner.storage.borrow().applied.unwrap_or_default())?;
                }
                return owner.message.set("Audio settings reloaded.".into());
            }
            Action::Refresh => {
                self.report.set(None)?;
                return player.test_output(ui, request, Operation::Discover);
            }
            Action::Test => return player.test_output(ui, request, Operation::Test),
            Action::Calibrate => {
                self.confirm.set(false)?;
                player.test_output(ui, request, Operation::Calibrate(self.report.clone()))?;
                if owner.working.get()? {
                    self.start_progress().inspect_err(|_| owner.cancel())?;
                }
                return Ok(());
            }
            Action::Recommend => {
                if !owner.enabled.get()? {
                    return Ok(());
                }
                if let Some(output) = self
                    .report
                    .get()?
                    .and_then(|report| report.recommendation)
                    .filter(|v| v.endpoint == request.endpoint)
                {
                    self.confirm.set(false)?;
                    self.request.set(output)?;
                    owner
                        .message
                        .set("Recommendation chosen. Click Apply to check and save it.".into())?;
                }
                return Ok(());
            }
            Action::Ok if state.applied == Some(request) => {
                dialog.accept()?;
                return Ok(());
            }
            Action::Replace => {
                if !state.replaceable() {
                    return owner
                        .message
                        .set("Only readable invalid settings can be replaced.".into());
                }
                if !self.confirm.get()? {
                    self.confirm.set(true)?;
                    return owner.message.set(
                        "Back up the invalid file and replace it? Press Confirm replacement."
                            .into(),
                    );
                }
                self.confirm.set(false)?;
            }
            Action::Apply | Action::Ok if state.invalid => {
                return owner
                    .message
                    .set("Choose Use for session or replace invalid settings.".into());
            }
            _ => {}
        }
        let page = self.clone();
        let data = prefs.clone();
        let commit = Box::new(move |ui: &mut Runtime| {
            if dialog.status().get()? != pert_ui::DialogStatus::Open
                || page.request.get()? != request
            {
                return Ok(());
            }
            let owner = &data.audio;
            let session = action == Action::Session || state.path.is_none();
            if session {
                owner.storage.borrow_mut().use_for_session(request);
            } else if let Err(error) = owner
                .storage
                .borrow_mut()
                .save(request, action == Action::Replace)
            {
                let message = format!("Audio settings not saved: {error}");
                data.warning(&message);
                page.failed.set(true)?;
                return owner.message.set(message);
            }
            page.failed.set(false)?;
            page.follow(&data)?;
            let outcome = if session {
                "Applied for this session"
            } else {
                "Saved for the next Play"
            };
            owner
                .message
                .set(format!("{outcome}. {}", owner.message.get()?))?;
            if action == Action::Ok {
                dialog.accept()?;
            } else {
                data.advance(ui)?;
            }
            Ok(())
        });
        player.test_output(ui, request, Operation::Validate(commit))
    }
    /// A list of values for one part of the request. It marks those that the device does
    /// not offer together with the other parts.
    fn choice<T: Copy + Eq + 'static>(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Preferences,
        (key, title): (&'static str, &'static str),
        value: &Signal<T>,
        all: &'static [T],
        part: fn(Output, T) -> (Output, String),
    ) -> Result<Property, RuntimeError> {
        let owner = &prefs.audio;
        let options = ReadSignal::combine(
            (&owner.choices, &self.request.read()?),
            move |(list, now)| {
                let choices = all.iter().map(|value| {
                    let (output, name) = part(*now, *value);
                    let offered = list.as_ref().is_none_or(|list| list.contains(&output));
                    let name = if offered {
                        name
                    } else {
                        format!("{name} (unavailable)")
                    };
                    Choice::new(*value, name)
                });
                choices.collect::<Vec<_>>()
            },
        )?;
        let page = self.clone();
        let select = Select::bound(ui, value.clone(), options)
            .enabled(ReadSignal::combine(
                (&owner.working, &owner.scanning),
                |(busy, scanning)| !*busy || *scanning,
            )?)
            .on_change(move |_, _| {
                page.confirm.set(false)?;
                page.report.set(None)
            });
        Ok(Property::new(format!("{key}-row"), title, select.key(key)))
    }

    /// What the chosen device says about the request, when that needs attention.
    fn availability(&self, prefs: &Preferences) -> Result<ReadSignal<String>, RuntimeError> {
        let owner = &prefs.audio;
        ReadSignal::combine(
            (
                &owner.enabled,
                &owner.scanning,
                &owner.choices,
                &self.request.read()?,
            ),
            |(enabled, scanning, list, request)| {
                match list {
                    _ if !enabled => "Turn on audio output to test or apply changes.",
                    _ if *scanning => "Looking for devices…",
                    None => "Stop playback and refresh to see what the devices offer.",
                    Some(list) if !list.contains(request) => {
                        "The device does not offer this combination. Choose another."
                    }
                    Some(_) => "",
                }
                .to_owned()
            },
        )
    }

    fn output(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Rc<Preferences>,
        refresh: Element,
    ) -> Result<Element, RuntimeError> {
        let data = prefs.clone();
        let enabled =
            pert_ui::Toggle::new(prefs.audio.enabled.clone(), "").on_change(move |_, _| {
                if let Some(open) = data.window.borrow().as_ref() {
                    (open.session)()?.audition.output_changed()?;
                }
                Ok(())
            });
        let rows = [
            Property::new("output-row", "Audio output", enabled.key("enable-output")),
            self.choice(
                ui,
                prefs,
                ("device", "Output device"),
                &self.request.endpoint,
                &Endpoint::ALL,
                |now, endpoint| (Output { endpoint, ..now }, endpoint.label().into()),
            )?,
            self.choice(
                ui,
                prefs,
                ("rate", "Sample rate"),
                &self.request.rate,
                &Rate::ALL,
                |now, rate| (Output { rate, ..now }, rate.label()),
            )?,
            self.choice(
                ui,
                prefs,
                ("period", "Buffer size"),
                &self.request.period,
                &Period::ALL,
                |now, period| (Output { period, ..now }, period.timed(now.rate)),
            )?,
        ];
        let help = concat!(
            "Auto takes the first rate that works of 48, 44.1 and 96 kHz, and 256 frames if ",
            "the device allows it. The time is for one buffer. The whole delay is longer."
        );
        let path = prefs.audio.storage.borrow().path.clone();
        let saved = ReadSignal::combine(
            (&self.applied, &self.invalid, &self.session),
            move |(applied, invalid, session)| {
                let choice = applied.map_or_else(|| "nothing chosen".into(), Output::label);
                match &path {
                    Some(path) if !invalid && !session => {
                        format!("Saved: {choice}\n{}", path.display())
                    }
                    _ => format!("For this session: {choice}"),
                }
            },
        )?;
        Ok(panels::titled(
            "output",
            "Output",
            [
                PropertyGrid::new(rows)
                    .resizable(false)
                    .persist(false)
                    .key("output-choices"),
                panels::note("availability", &self.availability(prefs)?)?,
                Label::new(help).color_role(ColorRole::Muted).key("auto"),
                SelectableText::new(saved).key("applied"),
                Row::new([refresh]).key("output-actions"),
            ],
        ))
    }

    /// What to do about settings that could not be read or written.
    fn recovery(&self, [session, reload, replace]: [Element; 3]) -> Result<Element, RuntimeError> {
        let problem = ReadSignal::combine(
            (&self.invalid, &self.applied, &self.session, &self.failed),
            |(invalid, applied, session, failed)| {
                match (invalid, applied) {
                    (true, None) => {
                        "The saved audio settings cannot be read. Playback waits until you choose what to do."
                    }
                    (true, Some(_)) => {
                        "The saved audio settings cannot be read. Your choice lasts for this session."
                    }
                    _ if *failed => "The audio settings could not be saved.",
                    _ if *session => {
                        "Your audio choice lasts for this session. Click Apply to save it."
                    }
                    _ => "",
                }
                .to_owned()
            },
        )?;
        let replace = View::new(replace)
            .visible_signal(self.replaceable.read_only())
            .key("replace-invalid");
        let shown = problem.map(|text| !text.is_empty())?;
        Ok(View::new(panels::titled(
            "problem",
            "Problem",
            [
                SelectableText::new(problem).key("problem-text"),
                Row::new([session, reload, replace])
                    .gap(6)
                    .key("session-actions"),
            ],
        ))
        .visible_signal(shown)
        .key("recovery"))
    }

    pub(super) fn fields(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Rc<Preferences>,
        playback: Element,
        midi: Element,
    ) -> Result<Element, RuntimeError> {
        let owner = &prefs.audio;
        let invoke = |action| {
            let page = self.clone();
            let prefs = prefs.clone();
            move |cx: &mut EventContext| {
                let page = page.clone();
                let prefs = prefs.clone();
                cx.defer(move |ui| page.run(ui, &prefs, action))?;
                Ok(())
            }
        };
        let ready = owner.working.map(|busy| !*busy)?;
        let enabled =
            ReadSignal::combine((&owner.enabled, &owner.working), |(on, busy)| *on && !*busy)?;
        let changed = ReadSignal::combine(
            (
                &enabled,
                &self.request.read()?,
                &self.applied,
                &self.session,
                &self.invalid,
            ),
            |(enabled, request, applied, session, invalid)| {
                let changed = *request != applied.unwrap_or_default();
                *enabled && !*invalid && (changed || *session)
            },
        )?;
        let confirm = self.confirm.map(|yes| {
            if *yes {
                "Confirm replacement".to_owned()
            } else {
                "Replace invalid settings…".to_owned()
            }
        })?;
        let refresh = Button::new("Refresh devices", invoke(Action::Refresh))
            .enabled(enabled.clone())
            .key("refresh");
        let recovery = self.recovery([
            Button::new("Use for session", invoke(Action::Session))
                .enabled(enabled.clone())
                .key("session"),
            Button::new("Retry reading", invoke(Action::Reload))
                .enabled(ready.clone())
                .key("retry-read"),
            Button::new(confirm, invoke(Action::Replace))
                .enabled(enabled)
                .key("replace"),
        ])?;
        let form = Column::new([
            recovery,
            self.output(ui, prefs, refresh)?,
            self.tests(
                prefs,
                invoke(Action::Test),
                invoke(Action::Calibrate),
                invoke(Action::Recommend),
            )?,
            midi,
        ])
        .gap(18)
        .align(pert_ui::Align::Stretch)
        .key("form");
        let reset = self.clone();
        let footer = Column::new([
            panels::note("audio-operation", &owner.message.read_only())?,
            Row::new([
                Button::new("Restore defaults", move |_| {
                    reset.confirm.set(false)?;
                    reset.report.set(None)?;
                    reset.request.set(Output::default())
                })
                .enabled(ready.clone())
                .key("reset-audio"),
                Row::new([
                    Button::new("Cancel", prefs.dismiss()).key("cancel-audio"),
                    Button::new("Apply", invoke(Action::Apply))
                        .enabled(changed)
                        .key("apply-audio"),
                    Button::new("OK", invoke(Action::Ok))
                        .enabled(ready)
                        .key("ok-audio"),
                ])
                .gap(6)
                .key("decide"),
            ])
            .justify(Justify::SpaceBetween)
            .key("commit"),
        ])
        .gap(6)
        .align(pert_ui::Align::Stretch)
        .key("footer");
        Ok(pert_ui::RegionLayout::new()
            .fixed()
            .top(playback)
            .center(ScrollArea::new(panels::inset(form)).key("scroll"))
            .bottom(footer)
            .key("audio"))
    }
}
