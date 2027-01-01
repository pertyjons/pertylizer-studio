//! Measurements belong to this dialog. They can only populate the draft.
use super::*;

impl Page {
    pub(super) fn start_progress(&self) -> Result<(), RuntimeError> {
        self.stopping.set(false)?;
        self.phase
            .set("Checking available audio settings…".into())?;
        self.progress.open()
    }

    pub(super) fn update_progress(&self, prefs: &Preferences) -> Result<(), RuntimeError> {
        use pert_ui::{DialogOutcome, DialogStatus};
        match self.progress.status().get()? {
            DialogStatus::Open if prefs.audio.working.get()? => {
                if let Some((phase, stopping)) = prefs.audio.calibration_status() {
                    self.stopping.set(stopping)?;
                    self.phase.set(phase)?;
                }
                return Ok(());
            }
            DialogStatus::Open => {
                self.progress.accept()?;
            }
            DialogStatus::Finished(DialogOutcome::Failed(reason)) => {
                prefs.audio.cancel();
                prefs.warning(&format!("Could not show test progress: {reason:?}"));
            }
            DialogStatus::Finished(_) => prefs.audio.cancel(),
            DialogStatus::Idle => return Ok(()),
        }
        self.progress.take_outcome()?;
        self.focus.set(Some("calibrate"));
        Ok(())
    }

    pub(super) fn progress_dialog(
        &self,
        body: Element,
        prefs: &Preferences,
    ) -> Result<Element, RuntimeError> {
        let owner = prefs.audio.clone();
        let stopping = self.stopping.clone();
        let phase = self.phase.clone();
        let panel = Column::new([
            Row::new([
                Spinner::new(true).key("measuring"),
                Label::new("Audio performance test").key("test-heading"),
            ])
            .align(pert_ui::Align::Center)
            .gap(8)
            .key("test-header"),
            Label::new(self.phase.clone()).key("test-phase"),
            Label::new("Silent playback · Usually 12–16 seconds").key("test-duration"),
            Button::new("Stop test", move |_| {
                owner.cancel();
                stopping.set(true)?;
                phase.set("Stopping test…".into())
            })
            .enabled(self.stopping.map(|v| !*v)?)
            .key("stop-calibration"),
        ])
        .gap(12)
        .key("test-progress");
        Ok(pert_ui::Dialog::new(self.progress.clone(), body, panel)
            .application_modal()
            .require_response()
            .key("calibration-dialog"))
    }

    pub(super) fn tests(
        &self,
        prefs: &Preferences,
        listen: impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static,
        run: impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static,
        select: impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static,
    ) -> Result<Element, RuntimeError> {
        let owner = &prefs.audio;
        let ready = ReadSignal::combine((&owner.enabled, &owner.working), |(enabled, busy)| {
            *enabled && !*busy
        })?;
        let testing =
            ReadSignal::combine((&owner.working, &owner.scanning), |(busy, scanning)| {
                *busy && !*scanning
            })?;
        let caption =
            testing.map(|testing| if *testing { "Stop test" } else { "Test sound" }.to_owned())?;
        let tester = owner.clone();
        let sound = Button::new(caption, move |cx| {
            if tester.testing()? {
                tester.cancel();
                return Ok(());
            }
            listen(cx)
        })
        .enabled(ReadSignal::combine(
            (&ready, &testing),
            |(ready, testing)| *ready || *testing,
        )?);
        let recommended =
            ReadSignal::combine((&self.report, &self.request.read()?), |(report, draft)| {
                report
                    .as_ref()
                    .and_then(|r| r.recommendation)
                    .is_some_and(|o| o.endpoint == draft.endpoint)
            })?;
        let results = self.report.map(|report| {
            report.as_ref().map_or_else(String::new, |report| {
                format!("{}\n{}", report.summary(), report.details)
            })
        })?;
        let help = concat!(
            "The performance test is silent and takes about 15 seconds. It measures how much ",
            "of each buffer's time the synth needs, and recommends a rate and a buffer size."
        );
        let recommend = Button::new("Use recommendation", select).enabled(ready.clone());
        Ok(panels::titled(
            "performance",
            "Test",
            [
                Row::new([
                    sound.key("test-audio"),
                    Button::new("Run performance test", run)
                        .enabled(ready)
                        .key("calibrate"),
                    View::new(recommend.key("recommend"))
                        .visible_signal(recommended)
                        .key("recommended"),
                ])
                .gap(6)
                .key("actions"),
                panels::note("measurements", &results)?,
                Label::new(help)
                    .color_role(pert_ui::ColorRole::Muted)
                    .key("performance-help"),
            ],
        ))
    }
}

#[cfg(test)]
mod tests;
