//! Loop recording input and takes.
use super::*;

impl PatternLoopPlayback {
    /// Arm multi-pass live loop recording on this shared playback session (`TAKE-INV-001..005`).
    ///
    /// Validates `config.arm` against the active snapshot revision, pattern, and loop window,
    /// requires unsnapped raw capture (`RecordingQuantization::Off`), refuses double-arming,
    /// and refuses arming while a structural replacement is in flight.
    pub fn arm_recording(&mut self, config: LoopRecordConfig) -> Result<(), JobError> {
        if self.faulted {
            return Err(rendering(
                "Pattern loop playback faulted; discard and re-prepare",
            ));
        }
        if self.pending_replacement.is_some() {
            return Err(preparation(
                "Cannot arm live loop recording while structural replacement is in flight",
            ));
        }
        if self.active_recording.is_some() {
            return Err(preparation("Live loop recording is already armed"));
        }
        if config.arm.base.revision() != self.snapshot.revision() {
            return Err(preparation(
                "Recording arm base revision does not match active playback snapshot",
            ));
        }
        if config.arm.pattern != self.pattern {
            return Err(preparation(
                "Recording arm target pattern does not match active playback pattern",
            ));
        }
        let recorder = ActiveLoopRecorder::arm(config, &self.clock)?;
        self.active_recording = Some(recorder);
        Ok(())
    }

    /// The stream frame at which the armed recording opens, after any count-in.
    pub fn recording_origin(&self) -> Option<FrameCount> {
        self.active_recording
            .as_ref()
            .map(ActiveLoopRecorder::capture_origin)
    }

    /// Whether a live loop recording session is currently armed.
    pub const fn is_recording_armed(&self) -> bool {
        self.active_recording.is_some()
    }

    /// Bind an independent concurrent input source (e.g. physical MIDI controller or QWERTY
    /// keyboard) to the armed recording session. Refuses unknown held-key or pedal state.
    pub fn bind_recording_source(
        &mut self,
        initial: CaptureSourceInitialState,
    ) -> Result<RecordingSourceId, JobError> {
        let Some(recorder) = self.active_recording.as_mut() else {
            return Err(preparation(
                "No active loop recording session to bind source",
            ));
        };
        let generation_raw = self.next_recording_source_gen;
        let next_gen = generation_raw
            .checked_add(1)
            .ok_or(JobError::Limit("recording source generation overflow"))?;
        let id = recorder.bind_source(generation_raw, initial)?;
        self.next_recording_source_gen = next_gen;
        Ok(id)
    }

    /// Explicitly fence a bound recording source at engine time `at`.
    ///
    /// Releases any monitor voices currently held on `source` so no voice is stranded,
    /// refuses subsequent events from `source` at `>= at` with `RefusedSourceFenced`, and
    /// non-destructively seals the take once all bound sources are fenced while leaving
    /// sequenced playback running undisturbed.
    pub fn fence_recording_source(
        &mut self,
        source: RecordingSourceId,
        at: SampleTime,
    ) -> Result<bool, JobError> {
        let outcome = {
            let Some(recorder) = self.active_recording.as_mut() else {
                return Err(preparation(
                    "No active loop recording session to fence source",
                ));
            };
            recorder.fence_source(source, at, &self.clock)?
        };
        for key in outcome.monitor_release_keys {
            let _ = self.monitor_note_off(key);
        }
        if outcome.all_fenced {
            let (sealed, remaining_keys) = {
                let Some(recorder) = self.active_recording.as_mut() else {
                    return Ok(true);
                };
                let sealed = recorder.seal(LoopRecordSealReason::AllSourcesFenced, &self.clock)?;
                let keys = recorder.drain_all_monitored_keys();
                (sealed, keys)
            };
            self.active_recording = None;
            self.sealed_recording = Some(sealed);
            for key in remaining_keys {
                let _ = self.monitor_note_off(key);
            }
        }
        Ok(outcome.all_fenced)
    }

    /// Offer a timestamped live input event from `source` to the armed recording session.
    ///
    /// Raw capture always runs BEFORE live monitoring voice admission: a monitoring refusal
    /// (voice limit, key range, or stream capacity) never erases captured input. Delayed
    /// historical events (`at < fence.at`) on an already-fenced source are captured without
    /// spawning new live monitor voices that could never be released after the fence.
    pub fn push_recording_input(
        &mut self,
        source: RecordingSourceId,
        at: SampleTime,
        event: CaptureSourceEvent,
    ) -> Result<CapturedInputOutcome, JobError> {
        let (capture, should_monitor) = {
            let Some(recorder) = self.active_recording.as_mut() else {
                return Err(preparation(
                    "No active loop recording session to receive input",
                ));
            };
            let already_fenced = recorder.is_source_fenced(source);
            let disp = recorder.push_input(source, at, event, &self.clock)?;
            let monitor = recorder.monitor_input()
                && !already_fenced
                && !matches!(
                    disp,
                    CaptureEventDisposition::RefusedUnknownSource
                        | CaptureEventDisposition::RefusedSourceFenced
                );
            (disp, monitor)
        };
        let monitor = if should_monitor {
            match event {
                CaptureSourceEvent::NoteOn { key, velocity } => {
                    let out = self.monitor_note_on(key, velocity);
                    if out == MonitorDispatchOutcome::Queued
                        && let Some(recorder) = self.active_recording.as_mut()
                    {
                        recorder.note_monitor_dispatched(source, key, true);
                    }
                    Some(out)
                }
                CaptureSourceEvent::NoteOff { key } => {
                    let out = self.monitor_note_off(key);
                    // Both `Queued` and `StreamCapacity` decrement `active_monitor` (the latter
                    // enqueues into `pending_monitor_releases`), so decrement `monitored_held`
                    // on both to prevent a later fence from releasing another source's voice.
                    if matches!(
                        out,
                        MonitorDispatchOutcome::Queued
                            | MonitorDispatchOutcome::Refused(MonitorRefusalReason::StreamCapacity)
                    ) && let Some(recorder) = self.active_recording.as_mut()
                    {
                        recorder.note_monitor_dispatched(source, key, false);
                    }
                    Some(out)
                }
                CaptureSourceEvent::SustainPedal { .. }
                | CaptureSourceEvent::UnsupportedMidi { .. } => None,
            }
        } else {
            None
        };
        Ok(CapturedInputOutcome { capture, monitor })
    }

    /// Seals the armed recording at the end of its last pass when an input at `at` comes
    /// after that pass, also when the device has not reported it yet. Returns whether it did.
    /// Call it once every input of the take has been pushed.
    pub fn end_recording_passes_before(&mut self, at: SampleTime) -> Result<bool, JobError> {
        let Some(recorder) = self.active_recording.as_mut() else {
            return Ok(false);
        };
        if !recorder.use_all_passes_before(at, &self.clock)? {
            return Ok(false);
        }
        self.seal_all_passes()?;
        Ok(true)
    }

    /// Convenience wrapper over [`Self::push_recording_input`] timestamped now, at
    /// [`LoopClock::input_time`].
    pub fn push_live_recording_input(
        &mut self,
        source: RecordingSourceId,
        event: CaptureSourceEvent,
    ) -> Result<CapturedInputOutcome, JobError> {
        let at = SampleTime::new(self.clock.input_time().as_u64());
        self.push_recording_input(source, at, event)
    }

    /// Inspect live completed segments and currently held notes in the armed recording take.
    pub fn live_recording_preview(&self) -> Result<Option<LiveTakePreview>, JobError> {
        match &self.active_recording {
            Some(recorder) => recorder.live_preview().map(Some),
            None => Ok(None),
        }
    }

    /// Disarm live recording, sealing the take non-destructively with explicit synthetic
    /// closures for any still-held keys while leaving sequenced loop playback running.
    pub fn disarm_recording(&mut self) -> Result<SealedLoopTake, JobError> {
        let sealed = {
            let Some(recorder) = self.active_recording.as_ref() else {
                return Err(preparation("No active loop recording session to disarm"));
            };
            recorder.seal(LoopRecordSealReason::Disarmed, &self.clock)?
        };
        self.active_recording = None;
        self.sealed_recording = Some(sealed.clone());
        Ok(sealed)
    }

    /// Borrow the most recently sealed take (from disarm, stop, panic, source fence, or pass limit).
    pub fn sealed_recording(&self) -> Option<&SealedLoopTake> {
        self.sealed_recording.as_ref()
    }

    /// Take ownership of the most recently sealed take.
    pub fn take_sealed_recording(&mut self) -> Option<SealedLoopTake> {
        self.sealed_recording.take()
    }

    pub(super) fn observe_recording_progress(&mut self) -> Result<(), JobError> {
        let should_seal = match self.active_recording.as_mut() {
            Some(recorder) => recorder.observe_progress(&self.clock)?,
            None => false,
        };
        if should_seal {
            self.seal_all_passes()?;
        }
        Ok(())
    }

    fn seal_all_passes(&mut self) -> Result<(), JobError> {
        let (sealed, release_keys) = {
            let Some(recorder) = self.active_recording.as_mut() else {
                return Ok(());
            };
            // Non-destructive seal before dropping the recorder so an error never loses the take.
            let sealed = recorder.seal(LoopRecordSealReason::MaxPassesReached, &self.clock)?;
            let keys = recorder.drain_all_monitored_keys();
            (sealed, keys)
        };
        self.active_recording = None;
        self.sealed_recording = Some(sealed);
        for key in release_keys {
            let _ = self.monitor_note_off(key);
        }
        Ok(())
    }
}
