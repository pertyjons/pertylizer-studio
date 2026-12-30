use super::*;
use crate::app::Session;
use crate::components::status::Message;
use crate::components::{panels, toolbar};
use pert_ui::{Choice, ScrollArea, Select, TextField, component::EventContext};

fn field(
    ui: &Runtime,
    rows: &mut Vec<Element>,
    key: &str,
    label: &str,
    value: &str,
) -> Signal<String> {
    let signal = ui.signal(value.to_owned());
    rows.push(Label::new(label.to_owned()).key(format!("{key}-title")));
    rows.push(
        TextField::new(signal.clone())
            .key(key.to_owned())
            .with_label(label),
    );
    signal
}

impl Editor {
    /// A menu of what "Render bars" can capture, kept up to date with the project.
    fn bars_source(&self, session: &Session, source: &Signal<super::bars::Source>) -> Element {
        let owner = session.owner.clone();
        let source = source.clone();
        Dynamic::new(self.revision.read_only(), move |ui, _| {
            let mut options = vec![Choice::new(None, "Master")];
            let mut known = source.get().is_ok_and(|chosen| chosen.is_none());
            for (target, name) in super::bars::sources(&owner.borrow().core.snapshot()) {
                known |= source
                    .get()
                    .is_ok_and(|chosen| chosen.as_ref() == Some(&target));
                options.push(Choice::new(Some(target), name));
            }
            // A removed source stays chosen, so that no other one is rendered instead.
            match source.get() {
                Ok(chosen) if !known => options.push(Choice::new(chosen, "Removed source")),
                Ok(_) => {}
                Err(e) => return Label::new(e.to_string()).key("error"),
            }
            match Select::new(ui, source.clone(), options) {
                Ok(select) => toolbar::explained(
                    "render-source",
                    select,
                    "Render the whole mix, one channel or return, or one Mod Grid signal",
                ),
                Err(e) => Label::new(e.to_string()).key("error"),
            }
        })
        .key("render-source-choice")
    }

    fn bars_rows(&self, ui: &Runtime, session: &Session, rows: &mut Vec<Element>) {
        let source = ui.signal(None);
        rows.push(Label::new("Source").key("render-source-title"));
        rows.push(self.bars_source(session, &source));
        let first = field(ui, rows, "render-first-bar", "From bar", "1");
        let count = field(ui, rows, "render-bars", "Bars", "4");
        let owner = session.owner.clone();
        let tx = self.jobs.tx.clone();
        let cancel = self.jobs.cancellation.clone();
        let message = self.message.clone();
        let controller = std::rc::Rc::downgrade(&session.audition);
        rows.push(toolbar::explained(
            "render-arrangement",
            Button::new("Render bars", move |_| {
                let Some(player) = controller.upgrade() else {
                    return Ok(());
                };
                let rate = player.analysis_rate();
                let bars = match super::bars::Bars::parse(
                    &first.get()?,
                    &count.get()?,
                    source.get()?,
                    rate,
                ) {
                    Ok(bars) => bars,
                    Err(e) => return message.set(Message::error(e)),
                };
                let token = Arc::new(AtomicBool::new(false));
                let snapshot = owner.borrow().core.snapshot();
                if tx
                    .try_send(Job::Bars(snapshot, Box::new(bars), token.clone()))
                    .is_err()
                {
                    return message.set("Capture queue busy".into());
                }
                cancel.replace(token);
                message.set(Message::info("Rendering…"))
            }),
            "Render these bars of the arrangement and analyze them",
        ));
    }

    pub(in crate::app::analyze) fn render_panel(
        &self,
        ui: &Runtime,
        session: &Session,
    ) -> Result<Element, RuntimeError> {
        let mut rows = Vec::new();
        self.bars_rows(ui, session, &mut rows);
        let selection = session.projection.active.clone();
        let instruments = session.instruments.clone();
        let names = instruments.names();
        let title = instruments.clone();
        rows.push(
            Label::new(ReadSignal::combine(
                (&selection, &names),
                move |(selected, names)| {
                    title
                        .resolve(selected.as_deref())
                        .and_then(|id| names.get(&id).cloned())
                        .unwrap_or_else(|| "Select a patch instrument".into())
                },
            )?)
            .key("render-instrument"),
        );
        let key = field(ui, &mut rows, "render-key", "MIDI key", "60");
        let velocity = field(ui, &mut rows, "render-velocity", "Velocity · 1–127", "100");
        let hold = field(ui, &mut rows, "render-hold", "Hold · ms", "1500");
        let tail = field(ui, &mut rows, "render-tail", "Tail · ms", "1000");
        let owner = session.owner.clone();
        let tx = self.jobs.tx.clone();
        let cancel = self.jobs.cancellation.clone();
        let message = self.message.clone();
        let controller = std::rc::Rc::downgrade(&session.audition);
        rows.push(toolbar::explained(
            "render-note",
            Button::new("Render note", move |_| {
                let Some(id) = instruments.resolve(selection.get()?.as_deref()) else {
                    return message.set("Select a patch instrument".into());
                };
                let Some(player) = controller.upgrade() else {
                    return Ok(());
                };
                let request = match Request::parse(
                    id,
                    &key.get()?,
                    &velocity.get()?,
                    &hold.get()?,
                    &tail.get()?,
                    player.analysis_rate(),
                ) {
                    Ok(r) => r,
                    Err(e) => return message.set(Message::error(e)),
                };
                let token = Arc::new(AtomicBool::new(false));
                let snapshot = owner.borrow().core.snapshot();
                if tx
                    .try_send(Job::Note(snapshot, request, token.clone()))
                    .is_err()
                {
                    return message.set("Capture queue busy".into());
                }
                cancel.replace(token);
                message.set(Message::info("Rendering…"))
            }),
            "Render one note of this instrument and analyze it",
        ));
        let cancel = self.jobs.cancellation.clone();
        let message = self.message.clone();
        rows.push(toolbar::explained(
            "cancel-render",
            Button::new("Cancel render", move |_| {
                cancel.cancel();
                message.set(Message::info("Render cancelled"))
            }),
            "Stop the render in progress",
        ));
        let path = field(ui, &mut rows, "capture-path", "New WAV or JSON path", "");
        let start = field(ui, &mut rows, "listen-start", "Listen from · ms", "0");
        let end = field(
            ui,
            &mut rows,
            "listen-end",
            "Until · ms (blank for end)",
            "",
        );
        {
            let frame = self.frame.clone();
            let start = start.clone();
            let end = end.clone();
            let actions = self.actions.clone();
            let notice = self.message.clone();
            let cancel = self.jobs.cancellation.clone();
            rows.push(toolbar::explained(
                "inspect-interval",
                Button::new("Inspect B range", move |_| {
                    let Some(clip) = frame.get()?.0.clip.clone() else {
                        return notice.set("No B capture".into());
                    };
                    match clip.excerpt(&start.get()?, &end.get()?) {
                        Ok(excerpt) => {
                            cancel.cancel();
                            notice.set(match actions.try_send(Action::Inspect(excerpt)) {
                                Ok(()) => Message::info("Inspecting selected interval"),
                                Err(_) => "Analyzer busy".into(),
                            })
                        }
                        Err(e) => notice.set(Message::error(e)),
                    }
                }),
                "Analyze only the part of B between Listen from and Until",
            ));
        }
        for name in ["A", "B"] {
            let frame = self.frame.clone();
            let selected = move || -> Result<_, RuntimeError> {
                let f = frame.get()?;
                Ok(if name == "A" {
                    f.0.reference.clone()
                } else {
                    f.0.clip.clone()
                })
            };
            let playback = std::rc::Rc::downgrade(&session.audition);
            let message = self.message.clone();
            let start = start.clone();
            let end = end.clone();
            let play = selected.clone();
            rows.push(toolbar::explained(
                &format!("listen-{name}"),
                Button::new(format!("Play {name}"), move |_| {
                    let Some(clip) = play()? else {
                        return message.set(Message::warning(format!("No {name} capture")));
                    };
                    let Some(player) = playback.upgrade() else {
                        return Ok(());
                    };
                    if clip.control() {
                        return message.set("A control signal has no sound to play".into());
                    }
                    if !player.audio().get()? {
                        return message.set("Enable audio output".into());
                    }
                    let label = clip.label.clone();
                    let excerpt = match clip.excerpt(&start.get()?, &end.get()?) {
                        Ok(range) => range,
                        Err(err) => return message.set(Message::error(err)),
                    };
                    message.set(if player.capture(excerpt)? {
                        Message::info(format!("Playing {name} · {label}"))
                    } else {
                        Message::error(format!("Preview unavailable · {}", player.status().get()?))
                    })
                }),
                format!("Play capture {name} between Listen from and Until"),
            ));
            let tx = self.jobs.tx.clone();
            let message = self.message.clone();
            let path = path.clone();
            rows.push(toolbar::explained(
                &format!("export-{name}"),
                Button::new(format!("Export {name}"), move |_: &mut EventContext| {
                    let Some(clip) = selected()? else {
                        return message.set(Message::warning(format!("No {name} capture")));
                    };
                    if tx.try_send(Job::Export(clip, path.get()?.into())).is_err() {
                        return message.set("Export queue busy".into());
                    }
                    message.set(Message::info(format!("Exporting {name}…")))
                }),
                format!("Save capture {name} to the path above"),
            ));
        }
        let player = std::rc::Rc::downgrade(&session.audition);
        rows.push(toolbar::explained(
            "stop-capture",
            Button::new("Stop", move |_| {
                if let Some(p) = player.upgrade() {
                    p.stop()?;
                }
                Ok(())
            }),
            "Stop playback",
        ));
        Ok(ScrollArea::new(panels::form(rows)).key("render-scroll"))
    }
}
