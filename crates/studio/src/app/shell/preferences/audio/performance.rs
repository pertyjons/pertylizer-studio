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
                Label::new("Audio performance test")
                    .style(pert_ui::TextStyle::Heading)
                    .key("test-heading"),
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

    pub(super) fn performance(
        &self,
        prefs: &Preferences,
        run: impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static,
        select: impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static,
    ) -> Result<Element, RuntimeError> {
        let owner = &prefs.audio;
        let ready = ReadSignal::combine((&owner.enabled, &owner.working), |(enabled, busy)| {
            *enabled && !*busy
        })?;
        let can_select = ReadSignal::combine(
            (&ready, &self.report, &self.request),
            |(ready, report, draft)| {
                *ready
                    && report
                        .as_ref()
                        .and_then(|r| r.recommendation)
                        .is_some_and(|o| o.endpoint == draft.endpoint)
            },
        )?;
        let results = self.report.map(|report| {
            report.as_ref().map_or_else(String::new, |report| {
                format!("{}\n{}", report.summary(), report.details)
            })
        })?;
        let help = concat!(
            "Silent synth test on the selected output. Percentages show DSP time ",
            "as a share of each block. Use recommendation edits the draft only."
        );
        Ok(Column::new([
            Row::new([
                Button::new("Run performance test", run)
                    .enabled(ready)
                    .key("calibrate"),
                Button::new("Use recommendation", select)
                    .enabled(can_select)
                    .key("recommend"),
            ])
            .gap(6)
            .key("actions"),
            SelectableText::new(help).wrap(true).key("performance-help"),
            SelectableText::new(results).wrap(true).key("measurements"),
        ])
        .gap(6)
        .key("performance"))
    }
}

#[cfg(test)]
mod tests;
