//! Seek, stop, resume and panic.
use super::*;

impl PatternLoopPlayback {
    /// Seek pattern loop playback to `tick` within the loop window. Releases active sequenced
    /// gates cleanly while leaving live monitored keys untouched.
    ///
    /// Refused while a structural replacement is in flight or while live recording is armed.
    pub fn seek(&mut self, tick: ClipTick) -> Result<(), JobError> {
        if self.pending_replacement.is_some() {
            return Err(preparation(
                "Cannot seek while structural replacement is in flight",
            ));
        }
        if self.active_recording.is_some() {
            return Err(preparation(
                "Cannot seek while live recording is armed; disarm first",
            ));
        }
        if tick < self.clock.window().start() || tick >= self.clock.window().end() {
            return Err(preparation("Seek tick lies outside half-open loop window"));
        }
        let target_frame = self.clock.tick_to_frame(tick)?;
        self.clock.record_seek(target_frame, self.playing)?;
        self.chase_after_seek = true;
        self.queue_all_sequenced_releases(self.stream.clock())
    }

    /// Stop sequenced loop playback and release all active sequenced gates with zero stuck notes
    /// (including across any queued or fading structural replacement).
    /// Live monitoring remains available, and stream consumption continues tracking cleanly.
    /// If live recording is armed, seals and retains the take non-destructively after releasing.
    pub fn stop_playback(&mut self) -> Result<(), JobError> {
        let stop_clock_res = self.clock.record_stop();
        self.playing = false;
        self.keep_unheard_seek();
        let seq_res = self.queue_all_sequenced_releases(self.stream.clock());
        let pending_res = if let Some(pending) = self.pending_replacement.as_mut() {
            // A seek that has not sounded yet still waits for the loop to go on.
            pending.chased_on_fade_start = !self.chase_after_seek;
            pending.queue_all_sequenced_releases(pending.stream.clock())
        } else {
            Ok(())
        };
        let seal_res = if let Some(recorder) = self.active_recording.as_ref() {
            match recorder.seal(LoopRecordSealReason::TransportStopped, &self.clock) {
                Ok(sealed) => {
                    self.active_recording = None;
                    self.sealed_recording = Some(sealed);
                    Ok(())
                }
                Err(error) => Err(error),
            }
        } else {
            Ok(())
        };
        stop_clock_res.and(seq_res).and(pending_res).and(seal_res)
    }

    /// A seek whose notes were queued but have not sounded waits for the loop to go on.
    pub(super) fn keep_unheard_seek(&mut self) {
        let chased_at = self.chased_at.take();
        self.chase_after_seek |= chased_at.is_some_and(|at| self.stream.clock() <= at);
    }

    /// Resume sequenced loop playback from the held loop position without breaking stream sync.
    pub fn resume_playback(&mut self) -> Result<(), JobError> {
        self.clock.record_resume()?;
        self.playing = true;
        Ok(())
    }

    /// Immediately release all active sequenced AND monitored gates with zero stuck notes
    /// (including across any queued or fading structural replacement).
    /// Always attempts every release queue before reporting any error, and seals any armed
    /// recording non-destructively so the take is never lost on error.
    pub fn panic(&mut self) -> Result<(), JobError> {
        let stop_clock_res = self.clock.record_stop();
        self.playing = false;
        self.keep_unheard_seek();
        let now = self.stream.clock();
        let seq_res = self.queue_all_sequenced_releases(now);
        let mon_res = self.queue_all_monitored_releases(now);
        let (pending_seq_res, pending_mon_res) =
            if let Some(pending) = self.pending_replacement.as_mut() {
                pending.chased_on_fade_start = !self.chase_after_seek;
                let p_now = pending.stream.clock();
                (
                    pending.queue_all_sequenced_releases(p_now),
                    pending.queue_all_monitored_releases(p_now),
                )
            } else {
                (Ok(()), Ok(()))
            };
        let seal_res = if let Some(recorder) = self.active_recording.as_mut() {
            let _ = recorder.drain_all_monitored_keys();
            match recorder.seal(LoopRecordSealReason::Panic, &self.clock) {
                Ok(sealed) => {
                    self.active_recording = None;
                    self.sealed_recording = Some(sealed);
                    Ok(())
                }
                Err(error) => Err(error),
            }
        } else {
            Ok(())
        };
        stop_clock_res
            .and(seq_res)
            .and(mon_res)
            .and(pending_seq_res)
            .and(pending_mon_res)
            .and(seal_res)
    }

    pub(super) fn cancel_incumbent_stream(&mut self) -> Result<(), JobError> {
        self.stream.interrupt();
        let mut complete = true;
        for pending in self.pending_outcomes.drain(..) {
            complete &= matches!(
                self.stream.take_outcome(pending.id),
                Some(AuditionOutcome::Cancelled | AuditionOutcome::Executed { .. })
            );
        }
        self.sounding_seq.clear();
        self.active_monitor.clear();
        self.pending_seq_releases.clear();
        self.pending_monitor_releases.clear();
        if !complete {
            return Err(preparation(
                "Missing or unexpected pattern loop cancellation receipt",
            ));
        }
        Ok(())
    }

    pub(super) fn cancel_pending(&mut self) -> Result<(), JobError> {
        let mut first_error = self.cancel_incumbent_stream().err();
        if let Some(mut pending) = self.pending_replacement.take() {
            pending.stream.interrupt();
            let mut complete = true;
            for item in pending.pending_outcomes.drain(..) {
                complete &= matches!(
                    pending.stream.take_outcome(item.id),
                    Some(AuditionOutcome::Cancelled | AuditionOutcome::Executed { .. })
                );
            }
            if !complete && first_error.is_none() {
                first_error = Some(preparation(
                    "Missing or unexpected pending replacement cancellation receipt",
                ));
            }
        }
        if let Some(observers) = self.observers.as_mut() {
            observers.end();
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}
