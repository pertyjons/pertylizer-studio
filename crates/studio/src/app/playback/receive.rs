//! Handles reports from the playback worker.
mod applied;
mod arrangement;
mod note;
use super::*;
use crate::console::Level;

impl State {
    pub(super) fn receive(&self, report: Report) -> Result<(), RuntimeError> {
        let Report { press, event } = report;
        if !self
            .current
            .borrow()
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &press))
            || press.stopped()
        {
            return Ok(());
        }
        if let Event::SamplePosition(at) = event {
            if matches!(
                press.source,
                Source::Sample(_) | Source::Key(..) | Source::MapKey(..)
            ) {
                self.sample_head.set(at)?;
            }
            return Ok(());
        }
        if matches!(press.source, Source::Sample(_) | Source::Capture(_)) {
            let (level, message) = match event {
                Event::Finished => (Level::Info, format!("Finished {}", press.source.label())),
                Event::Failed(reason) => (
                    Level::Error,
                    format!("Cannot preview {} · {reason}", press.source.label()),
                ),
                _ => return Ok(()),
            };
            return self.finish(&press, level, message);
        }
        self.show_load(&press)?;
        match event {
            Event::PatternPosition(id, pass, at) => {
                self.surface_live_underrun(&press)?;
                self.loop_at.set(Some((id, pass, at)))
            }
            // The end of a take comes another way, and can overtake what was shown of it.
            Event::Recording(live) => match &press.source {
                Source::Pattern(_, _, sequence) if sequence.is_taking() => {
                    self.recording.set(Some(Rc::new(live)))
                }
                _ => Ok(()),
            },
            Event::Meters(generation, levels) => {
                if let Source::Arrangement { updates, .. } = &press.source
                    && generation == updates.seek_generation()
                {
                    let window = MeterWindow::after(self.meters.get()?.as_deref(), levels);
                    self.meters.set(Some(Rc::new(window)))?;
                }
                Ok(())
            }
            Event::Position(at) => {
                self.surface_live_underrun(&press)?;
                self.position.set(Some(at))
            }
            Event::Underrun(underrun) => self.record_live_underrun(underrun, true),
            Event::Applied => self.applied(&press),
            Event::Sounding => Ok(()),
            event => match press.source.patch() {
                Some((instrument, _)) => self.note(&press, instrument, event),
                None => self.arrangement(&press, event),
            },
        }
    }

    /// Ends the gesture and shows why.
    fn finish(&self, press: &Press, level: Level, message: String) -> Result<(), RuntimeError> {
        self.current.take();
        self.end_controls()?;
        self.status.at(level, press.diagnostic(message))
    }
}

fn route(press: &Press) -> &'static str {
    if press.output.is_some() {
        "Audio output"
    } else {
        "No audio output"
    }
}
