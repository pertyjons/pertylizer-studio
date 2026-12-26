//! Draft validation, recovery and output controls.
use super::*;
use crate::app::playback::Operation;
#[derive(Clone, Copy, PartialEq)]
enum Action {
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
    fn run(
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
                if state.path.is_none() {
                    return owner
                        .message
                        .set("No audio preferences file for this session.".into());
                }
                if player.output_busy()? {
                    return owner
                        .message
                        .set("Stop playback before reading audio preferences.".into());
                }
                self.confirm.set(false)?;
                self.report.set(None)?;
                let dirty = self.dirty(prefs)?;
                let warning = owner.storage.borrow_mut().reload();
                if let Some(message) = warning {
                    return owner.message.set(message);
                }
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
                        .set("Recommendation selected. Apply to validate and save.".into())?;
                }
                return Ok(());
            }
            Action::Ok if state.applied == Some(request) => {
                dialog.accept()?;
                return Ok(());
            }
            Action::Replace => {
                if !state.invalid || !state.can_save() {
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
                owner.storage.borrow_mut().applied = Some(request);
            } else if let Err(error) = owner
                .storage
                .borrow_mut()
                .save(request, action == Action::Replace)
            {
                let message = format!("Audio settings not saved: {error}");
                data.warning(&message);
                return owner.message.set(message);
            }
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
    fn field(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Preferences,
        key: &'static str,
        title: &'static str,
        label: fn(Output) -> String,
        options: fn(Output) -> Vec<Output>,
    ) -> Result<Element, RuntimeError> {
        let picker = QuickPickController::new(ui);
        let open = picker.clone();
        let current = self.request.clone();
        let choices = prefs.audio.choices.clone();
        let button = Button::new(current.map(move |v| label(*v))?, move |_| {
            let list = choices.get()?;
            let items = options(current.get()?)
                .into_iter()
                .map(|value| {
                    let name = label(value);
                    let unavailable = list.as_ref().is_some_and(|list| !list.contains(&value));
                    PickItem::new(
                        name.clone(),
                        if unavailable {
                            format!("{name} (unavailable)")
                        } else {
                            name
                        },
                    )
                })
                .collect();
            open.open(items)
        })
        .enabled(prefs.audio.working.map(|busy| !*busy)?)
        .trailing_icon(pert_ui::Icon::ChevronDown)
        .key(key);
        let page = self.clone();
        let owner = prefs.audio.clone();
        let picker = QuickPick::new(picker, button, move |_, item| {
            if owner.working.get()? {
                return Ok(PickChoice::Refused("Wait for audio to stop".into()));
            }
            if let Some(value) = options(page.request.get()?)
                .into_iter()
                .find(|v| label(*v) == item.key)
            {
                page.confirm.set(false)?;
                page.report.set(None)?;
                page.request.set(value)?;
            }
            Ok(PickChoice::Done)
        })
        .name(title)
        .key("picker");
        Ok(Row::new([
            Label::new(title).key("title"),
            Tooltip::new(picker, title).key("control"),
        ])
        .gap(8)
        .key(format!("{key}-row")))
    }
    pub(super) fn fields(
        self: &Rc<Self>,
        ui: &Runtime,
        prefs: &Rc<Preferences>,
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
        let confirm = self.confirm.map(|yes| {
            if *yes {
                "Confirm replacement".to_owned()
            } else {
                "Replace invalid settings…".to_owned()
            }
        })?;
        let help = concat!(
            "Auto tries 48, 44.1 and 96 kHz. It prefers 256 frames within the ",
            "device range or the backend default. Period duration excludes other latency."
        );
        let stop = owner.clone();
        let reset = self.clone();
        let data = prefs.clone();
        let output = pert_ui::InlineToggle::new(owner.enabled.clone(), "Audio output")
            .on_change(move |_, _| {
                if let Some(open) = data.window.borrow().as_ref() {
                    (open.session)()?.audition.output_changed()?;
                }
                Ok(())
            })
            .key("enable-output");
        let performance =
            self.performance(prefs, invoke(Action::Calibrate), invoke(Action::Recommend))?;
        let form = Column::new([
            Label::new("Playback output")
                .style(pert_ui::TextStyle::Heading)
                .key("title"),
            output,
            self.field(
                ui,
                prefs,
                "device",
                "Output device",
                |v| v.endpoint.label().into(),
                |v| {
                    [Endpoint::System, Endpoint::PipeWire]
                        .map(|endpoint| Output { endpoint, ..v })
                        .to_vec()
                },
            )?,
            self.field(
                ui,
                prefs,
                "rate",
                "Sample rate",
                |v| v.rate.label(),
                |v| Rate::ALL.map(|rate| Output { rate, ..v }).to_vec(),
            )?,
            self.field(
                ui,
                prefs,
                "period",
                "Buffer period",
                |v| v.period.label(),
                |v| Period::ALL.map(|period| Output { period, ..v }).to_vec(),
            )?,
            SelectableText::new(help).wrap(true).key("auto"),
            Label::new(self.available.read_only()).key("availability"),
            Row::new([
                Button::new("Refresh devices", invoke(Action::Refresh))
                    .enabled(enabled.clone())
                    .key("refresh"),
                Button::new("Test sound", invoke(Action::Test))
                    .enabled(enabled.clone())
                    .key("test-audio"),
                Button::new("Stop test", move |_| {
                    stop.cancel();
                    Ok(())
                })
                .enabled(owner.working.read_only())
                .key("stop-test"),
            ])
            .gap(6)
            .key("test"),
            performance,
            SelectableText::new(self.active.read_only())
                .wrap(true)
                .key("active"),
            SelectableText::new(self.applied.read_only())
                .wrap(true)
                .key("applied"),
            Row::new([
                Button::new("Use for session", invoke(Action::Session))
                    .enabled(enabled.clone())
                    .key("session"),
                Button::new("Retry reading", invoke(Action::Reload))
                    .enabled(ready.clone())
                    .key("retry-read"),
            ])
            .gap(6)
            .key("session-actions"),
            Button::new(confirm, invoke(Action::Replace))
                .enabled(enabled.clone())
                .key("replace"),
        ])
        .gap(8)
        .key("form");
        let footer = Column::new([
            SelectableText::new(owner.message.read_only())
                .wrap(true)
                .key("audio-operation"),
            Row::new([
                Button::new("Restore defaults", move |_| {
                    reset.confirm.set(false)?;
                    reset.report.set(None)?;
                    reset.request.set(Output::default())
                })
                .enabled(ready.clone())
                .key("reset-audio"),
                Button::new("Cancel", prefs.dismiss()).key("cancel-audio"),
                Button::new("Apply", invoke(Action::Apply))
                    .enabled(enabled)
                    .key("apply-audio"),
                Button::new("OK", invoke(Action::Ok))
                    .enabled(ready)
                    .key("ok-audio"),
            ])
            .gap(6)
            .key("commit"),
        ])
        .gap(6)
        .key("footer");
        Ok(pert_ui::RegionLayout::new()
            .fixed()
            .center(ScrollArea::new(form).key("scroll"))
            .bottom(footer)
            .key("audio"))
    }
}
