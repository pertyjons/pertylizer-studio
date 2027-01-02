//! Starts keys, pattern loops and arrangements.
use super::super::keyboard::note_name;
use super::*;
use perty_project::{notes::NoteVelocity, sampling::UnitValue};

impl Controller {
    pub(in crate::app) fn analysis_rate(&self) -> perty_core::units::DeviceSampleRate {
        self.state.rate.get()
    }
    pub(in crate::app) fn capture(
        &self,
        clip: crate::app::analyze::Excerpt,
    ) -> Result<bool, RuntimeError> {
        self.start(Source::Capture(clip))
    }
    pub(in crate::app) fn sample(
        &self,
        preview: crate::app::samples::Preview,
    ) -> Result<bool, RuntimeError> {
        self.start(Source::Sample(preview))
    }
    pub(in crate::app) fn map_key(
        &self,
        instrument: InstrumentId,
        note: MidiNote,
        velocity: perty_render::owned_patch::jobs::MidiVelocityByte,
    ) -> Result<bool, RuntimeError> {
        self.start(Source::MapKey(instrument, note, velocity))
    }
    pub(in crate::app) fn press(
        &self,
        instrument: InstrumentId,
        note: MidiNote,
    ) -> Result<bool, RuntimeError> {
        if self.play_along(instrument, note) {
            return Ok(true);
        }
        let started = self.start(Source::Key(instrument, note, None))?;
        if started {
            self.remember(note)?;
        }
        Ok(started)
    }
    /// Plays a key of the looping instrument over the loop until `pointer_up`.
    fn play_along(&self, instrument: InstrumentId, note: MidiNote) -> bool {
        let same = self
            .state
            .current
            .borrow()
            .as_ref()
            .is_some_and(|p| matches!(p.source, Source::Pattern(id, ..) if id == instrument));
        if !same || self.held().is_some() {
            return false;
        }
        self.state.physical.set(Some((instrument, note)));
        self.monitor(note, Some(NoteVelocity::new(UnitValue::MAX)));
        true
    }
    fn remember(&self, key: MidiNote) -> Result<(), RuntimeError> {
        let recent = super::super::keyboard::Recent { key, place: None };
        self.state.recent.update(|notes| recent.add(notes))
    }
    /// Why an instrument has no sound for a key, or `None` when it can play it.
    pub(in crate::app) fn refusal(
        &self,
        instrument: InstrumentId,
        note: MidiNote,
    ) -> Option<String> {
        let snapshot = self.state.snapshot.borrow();
        let mut instruments = snapshot.document().data().instruments.iter();
        let performance = &instruments.find(|i| i.id == instrument)?.performance;
        perty_render::owned_patch::jobs::audition::Audition::accepts(performance, note)
            .err()
            .map(|reason| format!("{} is silent · {reason}", note_name(note)))
    }
    /// Holds another key beside the one that is held already.
    pub(in crate::app) fn join(&self, note: MidiNote) -> Result<(), RuntimeError> {
        // A failed preview can still own its physical key until release.
        if self.state.current.borrow().is_none() {
            return Ok(());
        }
        self.chord(note, Some(NoteVelocity::new(UnitValue::MAX)));
        self.remember(note)
    }
    /// Releases one key while others are held. Hold keeps all of them.
    pub(in crate::app) fn leave(&self, note: MidiNote) {
        self.chord(note, None);
    }
    fn chord(&self, note: MidiNote, velocity: Option<NoteVelocity>) {
        if let Some(press) = self.state.current.borrow().as_ref()
            && matches!(press.source, Source::Key(..))
            && !press.released()
            && (velocity.is_some() || !press.latch)
        {
            press.keys.push(|| sequence::Input {
                midi: None,
                key: note,
                velocity,
                at: None,
            });
        }
    }

    pub(in crate::app) fn play_bar(
        &self,
        instrument: InstrumentId,
        bar: super::super::phrase::Bar,
    ) -> Result<bool, RuntimeError> {
        // An empty pattern loops too, so there is something to play and record over.
        let note = bar
            .notes
            .first()
            .map_or(MidiNote::C4, |(_, first)| first.pitch);
        let revision = self.state.snapshot.borrow().revision();
        let layer = self.layer_of(bar.id);
        self.start(Source::Pattern(
            instrument,
            note,
            sequence::Sequence::new(bar, revision, layer, self.state.metronome.clone()),
        ))
    }

    pub(in crate::app) fn play(&self) -> Result<(), RuntimeError> {
        self.state.finish_cancel(false)?;
        let snapshot = self.state.snapshot.borrow();
        if !has_placed_pattern(snapshot.document().data()) {
            return self.state.status.announce(
                crate::console::Level::Error,
                "Place a pattern in Arrangement before playing".into(),
            );
        }
        let initial_revision = snapshot.revision();
        let region = snapshot.document().data().transport.loop_region;
        drop(snapshot);
        self.start(Source::Arrangement {
            repeat: AtomicBool::new(self.state.repeat.get()?),
            seek: Default::default(),
            region: region.into(),
            updates: Arc::new(ArrangementUpdates::new(initial_revision)),
        })
        .map(|_| ())
    }

    pub(super) fn start(&self, source: Source) -> Result<bool, RuntimeError> {
        if self.coordinator.busy() {
            self.state
                .status
                .set("Wait for the audio test to finish".into())?;
            return Ok(false);
        }
        let looping = !matches!(source, Source::Key(_, _, None));
        self.state.finish_cancel(false)?;
        if self.held().is_some() {
            if looping {
                self.state
                    .status
                    .set("Release the keyboard before looping or playing".into())?;
            }
            return Ok(false);
        }
        let state = &self.state;
        match state.current.borrow().as_ref().map(|p| &p.source) {
            Some(Source::Arrangement { .. }) => {
                if !matches!(source, Source::Arrangement { .. }) {
                    state
                        .status
                        .set("Stop the arrangement before starting another preview".into())?;
                }
                return Ok(false);
            }
            Some(Source::Pattern(..)) => {
                state
                    .status
                    .set("Stop the current loop before starting another preview".into())?;
                return Ok(false);
            }
            _ => {}
        }
        // A new request can replace previews without a physical key, but a
        // full queue must leave the current audition and its output intact.
        let replacing_preview = state.current.borrow().as_ref().is_some_and(|p| {
            matches!(
                p.source,
                Source::Sample(_) | Source::Capture(_) | Source::MapKey(..)
            )
        });
        // The worker takes the next key only once the previous release has rendered.
        let queued_midi = source.is_midi_key()
            && state
                .current
                .borrow()
                .as_ref()
                .is_some_and(|p| matches!(p.source, Source::Key(..)) && p.released());
        if !replacing_preview
            && !queued_midi
            && state.current.borrow().is_some()
            && !state.settled.get()
        {
            state
                .status
                .set("Waiting for the previous release".into())?;
            return Ok(false);
        }
        // Preserve the terminal report (including the backend reason) if a
        // device failed after release and its report is still in the mailbox.
        if state
            .current
            .borrow()
            .as_ref()
            .and_then(|old| old.output.as_ref())
            .is_some_and(|gate| gate.failed())
        {
            state.status.error(
                device::shutdown_warning()
                    .unwrap_or("Audio output failed · Waiting for device shutdown")
                    .to_owned(),
            )?;
            return Ok(false);
        }
        let snapshot = self.state.snapshot.borrow().clone();
        let output = if state.audio.get()? {
            let Some(request) = self.coordinator.storage.borrow().applied else {
                state.status.error(
                    "Output blocked. Open Settings → Audio to recover audio.json.".to_owned(),
                )?;
                return Ok(false);
            };
            Some(
                state
                    .current
                    .borrow()
                    .as_ref()
                    .filter(|_| !replacing_preview)
                    .and_then(|old| old.output.clone())
                    .unwrap_or_else(|| {
                        std::sync::Arc::new(super::output::Gate::requested(request))
                    }),
            )
        } else {
            None
        };
        let label = source.label();
        let preparing = match source.patch() {
            Some((instrument, _)) => {
                format!("Preparing {} · Instrument {}", label, instrument.as_u64())
            }
            None if matches!(source, Source::Sample(_) | Source::Capture(_)) => {
                format!("Playing {label}")
            }
            None => "Preparing arrangement".into(),
        };
        let press = Arc::new(Press {
            missing_at_press: output
                .as_ref()
                .map_or(FrameCount::ZERO, |gate| gate.missing()),
            output,
            source,
            keys: sequence::Keys::default(),
            revision: snapshot.revision(),
            controls: live_edit::Lane::default(),
            latch: !looping && state.hold.get()?,
            release: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            load: Default::default(),
        });
        let mut accepted = false;
        let running_snapshot = snapshot.clone();
        let message = match self.requests.try_send(Request {
            press: press.clone(),
            snapshot,
        }) {
            Ok(()) => {
                accepted = true;
                #[cfg(target_os = "linux")]
                self.coordinator.midi.update(&press, &running_snapshot);
                if replacing_preview {
                    // The single worker retires the old stream before opening
                    // the next request, which has its own output gate.
                    let _cancelled = self.invalidate();
                }
                if !looping {
                    state.physical.set(press.source.patch());
                }
                if matches!(press.source, Source::Arrangement { .. }) {
                    state
                        .arrangement_synced_ordinal
                        .set(press.revision.ordinal().as_u64());
                }
                state.sample_head.set(Vec::new())?;
                state.preview_loop.set(match &press.source {
                    Source::Sample(preview) => preview.loop_region().map(|r| (preview.id(), r)),
                    _ => None,
                })?;
                state.running_snapshot.replace(Some(running_snapshot));
                state.pending_committed.borrow_mut().clear();
                let previous = {
                    // Samples and captures play back what is already rendered.
                    if !matches!(press.source, Source::Sample(_) | Source::Capture(_)) {
                        state.latest.replace(Some(press.clone()));
                    }
                    state.current.replace(Some(press))
                };
                state.previous.set(
                    previous
                        .filter(|old| old.missed() != FrameCount::ZERO)
                        .map(|old| old.diagnostic("Previous note".into()))
                        .unwrap_or_default(),
                )?;
                state.rejected.borrow_mut().clear();
                state.rejection.set(String::new())?;
                state.drafts.borrow_mut().clear();
                state.available.take();
                state.settled.set(false);
                // The new snapshot already includes any edit to the old tail.
                state.waiting.set(None);
                state.updating.set(false);
                state.refused.set(None);
                state.deferred.take();
                state.plan.set(None);
                state.plan_warning.take();
                state.live.set(String::new())?;
                state.heard.set(String::new())?;
                state.take.set(Take::default())?;
                state.warning.set(String::new())?;
                state.underrun.set(String::new())?;
                state.underrun_missing.set(FrameCount::ZERO);
                state.underrun_detailed.set(false);
                state.last_underrun_log.set(None);
                preparing
            }
            Err(mpsc::TrySendError::Full(_)) => "Preview busy. Try again.".to_owned(),
            Err(mpsc::TrySendError::Disconnected(_)) => "Preview worker unavailable".to_owned(),
        };
        if accepted {
            state.status.set(message)?;
        } else {
            state.status.error(message)?;
        }
        Ok(accepted)
    }
}
