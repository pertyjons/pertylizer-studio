//! The Record panel. Choices that belong to the take are fixed while it exists.
use super::*;
use crate::components::{panels, toolbar};
use pert_ui::{
    Choice, Dynamic, Icon, Property, PropertyGrid, Select, StateOwner, Toggle, ToolEdge,
    ToolWindow, ToolWindowController,
};

impl Recorder {
    /// The Record button in the transport. It is lit while recording.
    pub(in crate::app) fn button(self: &Rc<Self>) -> Element {
        let recorder = self.clone();
        pert_ui::InlineToggle::new(self.lit.clone(), "Record over the pattern loop")
            .icon(Icon::Record)
            .on_change(move |_, _| recorder.toggle())
            .key("record")
    }

    fn progress(&self) -> Result<ReadSignal<String>, RuntimeError> {
        ReadSignal::combine(
            (
                &self.phase.read_only(),
                &self.audition.recording(),
                &self.passes.read_only(),
                &self.pattern,
            ),
            |(phase, live, passes, pattern)| match (phase, live) {
                (Phase::Ready, _) => pattern.map_or_else(
                    || "Choose a pattern to record in".to_owned(),
                    |id| format!("Ready · P{}", id.as_u64()),
                ),
                (Phase::Recording, None) => "Waiting for the loop".into(),
                (Phase::Recording, Some(live)) => match live.count_in {
                    Some(beats) => format!("Count-in · {beats}"),
                    None => {
                        let notes = count(live.notes, "note", "notes");
                        format!("Recording · Pass {} · {notes}", live.pass)
                    }
                },
                (Phase::Review, _) => format!("Take · {}", count(passes.len(), "pass", "passes")),
            },
        )
    }

    pub(in crate::app) fn window(
        self: &Rc<Self>,
        controller: &ToolWindowController,
        opens: bool,
    ) -> Result<ToolWindow, RuntimeError> {
        if opens {
            self.panel.replace(Some(controller.clone()));
        }
        let recording = self.phase.read_only().map(|p| *p == Phase::Recording)?;
        let review = self.phase.read_only().map(|p| *p == Phase::Review)?;
        let recorder = self.clone();
        let name = recording.map(|on| if *on { "Stop" } else { "Record" }.to_owned())?;
        let start =
            Button::new(name, move |_| recorder.toggle()).enabled(review.map(|review| !review)?);
        let apply = self.clone();
        let discard = self.clone();
        let actions = Row::new([
            toolbar::explained(
                "record-start",
                start,
                "Record keys over the loop. MIDI pedal and controller data block Apply.",
            ),
            toolbar::explained(
                "record-apply",
                Button::new("Apply", move |_| apply.apply()).enabled(self.applicable.read_only()),
                "Add the chosen passes to the pattern as one undo step, and remove the rest",
            ),
            toolbar::explained(
                "record-discard",
                Button::new("Discard", move |_| discard.discard()).enabled(review.clone()),
                "Remove the take. The pattern does not change",
            ),
        ])
        .gap(6)
        .key("record-actions");
        let detail = ReadSignal::combine(
            (&self.outcome.read_only(), &self.message.read_only()),
            |(outcome, message)| {
                [outcome.as_str(), message.as_str()]
                    .into_iter()
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            },
        )?;
        let recorder = self.clone();
        let shown =
            ReadSignal::combine((&review, &self.passes.read_only()), |(review, passes)| {
                review.then(|| passes.clone())
            })?;
        // The choices for the next take give way to the passes of a finished one.
        let rest = Dynamic::new(shown, move |cx, passes| {
            match passes {
                Some(passes) => recorder.review_rows(cx, passes),
                None => recorder.options(cx),
            }
            .unwrap_or_else(|error| Label::new(error.to_string()).key("error"))
        });
        let body = panels::form(vec![
            Label::new(self.progress()?).key("record-progress"),
            actions,
            Label::new(detail).key("record-outcome"),
            rest.key("record-rest"),
        ]);
        Ok(ToolWindow::new(
            "record-panel",
            "Record",
            ScrollArea::new(body).key("record-scroll"),
        )
        .edge(ToolEdge::Right)
        .icon(Icon::Record)
        .extent(Length::new(348.)?))
    }

    fn options(&self, ui: &impl StateOwner) -> Result<Element, RuntimeError> {
        let free = self.phase.read_only().map(|phase| *phase == Phase::Ready)?;
        let mode = Select::new(
            ui,
            self.replace.clone(),
            [Choice::new(false, "Overdub"), Choice::new(true, "Replace")],
        )
        .map_err(pert_ui::ApplicationError::new)?
        .enabled(free.clone());
        let mut grids = vec![Choice::new(None, "Off")];
        grids.extend([4, 8, 16, 32].map(|d| {
            let step = TickSpan::new(phrase::BAR.as_u64() / d);
            Choice::new(Some(step), format!("1/{d}"))
        }));
        let snap = Select::new(ui, self.snap.clone(), grids)
            .map_err(pert_ui::ApplicationError::new)?
            .enabled(free.clone());
        let audition = self.audition.clone();
        let click = Toggle::new(self.metronome.clone(), "Metronome").on_change(move |_, on| {
            audition.metronome(on);
            Ok(())
        });
        Ok(Column::new([
            PropertyGrid::new([
                Property::new(
                    "mode",
                    "Mode",
                    toolbar::explained(
                        "record-mode",
                        mode,
                        "Overdub adds notes. Replace also removes the notes that start in the loop",
                    ),
                ),
                Property::new(
                    "snap",
                    "Snap",
                    toolbar::explained(
                        "record-snap",
                        snap,
                        "Moves where notes start when the take is applied. Lengths are kept",
                    ),
                ),
            ])
            .key("record-options"),
            toolbar::explained(
                "record-count-in",
                Toggle::new(self.count_in.clone(), "Count-in").enabled(free),
                "Wait for the next start of the loop, at least three beats",
            ),
            toolbar::explained("metronome", click, "Click on every beat of a pattern loop"),
        ])
        .align(pert_ui::Align::Stretch)
        .gap(panels::INSET)
        .key("record-choices"))
    }

    /// The passes to choose from. An unusable take has none.
    fn review_rows(
        self: &Rc<Self>,
        ui: &impl StateOwner,
        passes: &[PassRow],
    ) -> Result<Element, RuntimeError> {
        let mut rows = Vec::new();
        for &(pass, notes) in passes {
            let on = self.chosen.get()?.contains(&pass);
            let recorder = self.clone();
            let id = pass.as_u64();
            rows.push(
                Toggle::new(
                    ui.signal(on),
                    format!("Pass {id} · {}", count(notes, "note", "notes")),
                )
                .on_change(move |_, on| {
                    recorder.chosen.update(|chosen| {
                        if on {
                            chosen.insert(pass);
                        } else {
                            chosen.remove(&pass);
                        }
                    })?;
                    recorder.choose()
                })
                .key(format!("record-pass-{id}")),
            );
        }
        if !passes.is_empty() {
            let recorder = self.clone();
            rows.push(toolbar::explained(
                "record-trim",
                Toggle::new(self.trim.clone(), "Trim held notes")
                    .on_change(move |_, _| recorder.choose()),
                "End a note with the last chosen pass, when it was held into one that is not chosen",
            ));
        }
        // Hearing a replacement would need the old notes to be silent.
        if !passes.is_empty() && !self.replace.get()? {
            let recorder = self.clone();
            rows.push(toolbar::explained(
                "record-listen",
                Toggle::new(self.listen.clone(), "Listen to chosen passes")
                    .on_change(move |_, _| recorder.choose()),
                "Play the chosen passes with the loop",
            ));
        }
        Ok(Column::new(rows)
            .align(pert_ui::Align::Stretch)
            .gap(panels::INSET)
            .key("record-review"))
    }
}
