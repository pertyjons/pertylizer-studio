//! Reports while a key or a pattern loop plays.
use super::*;

impl State {
    fn followed(&self, revision: ProjectRevision) -> Option<String> {
        let mut following = self.following.borrow_mut();
        let told = following.take_if(|(told, _)| *told == revision);
        told.map(|(_, text)| text)
    }

    pub(super) fn note(
        &self,
        press: &Arc<Press>,
        instrument: InstrumentId,
        event: Event,
    ) -> Result<(), RuntimeError> {
        let note = press.source.label();
        let id = instrument.as_u64();
        let text = match event {
            Event::ArrangementPrepared(..)
            | Event::ArrangementUpdated(..)
            | Event::ArrangementLiveRejected(_)
            | Event::ArrangementWarning(..)
            | Event::Underrun(_)
            | Event::Sounding
            | Event::Applied
            | Event::Recording(_)
            | Event::SamplePosition(_)
            | Event::Meters(..)
            | Event::Position(..)
            | Event::PatternPosition(..) => return Ok(()),
            Event::Bar(revision, warning) => {
                let Source::Pattern(_, _, sequence) = &press.source else {
                    return Ok(());
                };
                if sequence
                    .pending(revision)
                    .map_err(pert_ui::ApplicationError::new)?
                {
                    if let Some(message) = warning {
                        self.warning.set(message)?;
                    }
                    return Ok(());
                }
                self.warning.set(warning.unwrap_or_default())?;
                let newest = self.snapshot.borrow().clone();
                if newest.revision() == revision {
                    self.running_snapshot.replace(Some(newest));
                }
                return self.live.set(self.followed(revision).unwrap_or_else(|| {
                    format!("Loop · {note} · revision {}", revision.ordinal().as_u64())
                }));
            }
            Event::BarRefused(revision, reason, news) => {
                let Source::Pattern(_, _, sequence) = &press.source else {
                    return Ok(());
                };
                // A newer revision is on its way and tells its own result.
                if sequence
                    .pending(revision)
                    .map_err(pert_ui::ApplicationError::new)?
                {
                    if let Some(news) = news {
                        self.warning.set(news)?;
                    }
                    return Ok(());
                }
                self.warning.set(reason)?;
                return self.live.set(format!(
                    "Loop · {note} · playing on as before the last change"
                ));
            }
            Event::Heard(played) => {
                if played.held.is_none() {
                    let recent = super::super::super::keyboard::Recent {
                        key: played.key,
                        place: Some((played.pass, played.start)),
                    };
                    self.recent.update(|notes| recent.add(notes))?;
                }
                if let Source::Pattern(_, _, sequence) = &press.source {
                    self.take.update(|take| take.hear(sequence.id(), played))?;
                }
                let place = format!(
                    "Played {} at {} · pass {}",
                    super::super::super::keyboard::note_name(played.key),
                    crate::app::roll::inspector::position(played.start),
                    played.pass.as_u64().saturating_add(1),
                );
                return self.heard.set(match played.held {
                    Some(held) => format!("{place} · {} ticks", held.as_u64()),
                    None => place,
                });
            }
            Event::SettingsTaken(snapshot) => {
                let revision = snapshot.revision();
                self.running_snapshot.replace(Some(snapshot));
                return self.live.set(self.followed(revision).unwrap_or_else(|| {
                    format!("Settings · revision {}", revision.ordinal().as_u64())
                }));
            }
            Event::SettingsRefused(reason) => {
                self.warning.set(reason)?;
                return (self.live).set(format!("{note} · playing on as before the last change"));
            }
            Event::KeyRefused(reason) => return self.warning.set(reason),
            Event::Prepared(rate, targets, warning) => {
                self.apply_prepared_targets(press, rate, targets)?;
                return self.warning.set(warning.unwrap_or_default());
            }
            Event::Rendering(voices, rate) if !press.released() => {
                let route = rate.map_or_else(
                    || route(press).to_owned(),
                    |rate| format!("Audio · {} Hz", rate.as_u32()),
                );
                format!(
                    "Rendering {note} · Instrument {id} · {} voices · {route}",
                    voices.get()
                )
            }
            Event::Silent if !press.released() => {
                format!("No signal yet · {note} · Instrument {id}")
            }
            Event::Rendering(..) | Event::Silent => return Ok(()),
            Event::Finished => {
                self.current.take();
                self.end_controls()?;
                press.diagnostic(self.status.get()?)
            }
            Event::TailLimit => {
                return self.finish(
                    press,
                    Level::Warning,
                    format!("Released {note} · Preview tail stopped after 30 seconds"),
                );
            }
            Event::Released(signal) => {
                self.settled.set(true);
                if signal {
                    format!("Released {note} · Instrument {id} · {}", route(press))
                } else {
                    format!("Released {note} · No signal before release")
                }
            }
            Event::Failed(reason) => {
                eprintln!("[studio] preview failed ({note} · Instrument {id}): {reason}");
                if matches!(press.source, Source::Pattern(..)) {
                    press.stop.store(true, Ordering::Release);
                }
                self.failed_key.replace(Arc::downgrade(press));
                self.current.take();
                self.waiting.set(None);
                self.end_controls()?;
                if press.latch && !press.released() {
                    self.hold.set(false)?;
                }
                return self.status.error(press.diagnostic(format!(
                    "Cannot preview {note} · Instrument {id} · {reason}"
                )));
            }
        };
        self.status.set(text)
    }
}
