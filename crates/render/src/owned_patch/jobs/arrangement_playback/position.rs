//! Seeks and musical position.
use super::*;

impl ArrangementPlayback {
    pub(super) fn try_dispatch_requested_seek(&mut self) -> Result<(), JobError> {
        self.drain_completed()?;
        if self.pending_replacement.is_some() || self.control.has_outstanding() || self.finished {
            return Ok(());
        }
        let Some(target) = self.requested_seek.take() else {
            return Ok(());
        };
        let target_tick = SongTick::new(target.as_u64().min(self.end_tick.as_u64()));
        let mut frame = self
            .clock
            .position_of(MusicalTick::new(target_tick.as_u64()))
            .map_err(rendering)?
            .as_u64();
        if frame >= self.end_frame.as_u64() {
            frame = self.end_frame.as_u64().saturating_sub(1);
        }
        let at = SampleTime::new(align_up_quantum(self.audio.clock().as_u64())?);
        let mut cmd = self
            .control
            .prepare_play_at(at, PlanPosition::new(frame))
            .map_err(rendering)?;
        if let Err(error) = self.apply_overrides_to_play_command(&mut cmd) {
            let _ = self.control.cancel(cmd);
            return Err(error);
        }
        self.audio
            .enqueue(cmd)
            .map_err(|(_, error)| rendering(error))?;
        self.around.jumped(frame);
        let jump_output = at.as_u64() + u64::from(QUANTUM_FRAMES);
        if self.audio_frames_pulled >= jump_output {
            self.clear_mixer_levels();
            self.active_origin_output = jump_output;
            self.active_start_frame = frame;
            self.pending_jump = None;
        } else {
            self.pending_jump = Some((jump_output, frame));
        }
        Ok(())
    }

    /// Schedule a sample-exact seek at the next quantum boundary while keeping playback running.
    /// If transport is currently busy (e.g., initial Play or a replacement is in flight),
    /// the latest requested target is retained and dispatched as soon as the session is ready.
    pub fn seek(&mut self, target: SongTick) -> Result<(), JobError> {
        self.drain_completed()?;
        if self.finished {
            return Err(JobError::State);
        }
        self.requested_seek = Some(target);
        self.try_dispatch_requested_seek()
    }

    /// Whether an accepted seek has not reached the output yet.
    #[must_use]
    pub const fn seek_pending(&self) -> bool {
        self.requested_seek.is_some() || self.pending_jump.is_some()
    }

    pub(super) fn current_musical_frame(&self, at_output: u64) -> u64 {
        let mut origin = self.active_origin_output;
        let mut start = self.active_start_frame;
        if let Some((jump_output, jump_frame)) = self.pending_jump
            && at_output >= jump_output
        {
            origin = jump_output;
            start = jump_frame;
        }
        start.saturating_add(at_output.saturating_sub(origin))
    }

    /// Where a plan with the tempo of `next` has what this one plays at `position`.
    pub(super) fn position_in(
        &self,
        next: &TempoMap,
        position: PlanPosition,
    ) -> Result<PlanPosition, JobError> {
        let tick = self.tick_at(position)?.as_u64();
        let span = |clock: &TempoMap| -> Result<(u64, u64), JobError> {
            let at = |tick| clock.position_of(MusicalTick::new(tick)).map_err(rendering);
            let start = at(tick)?.as_u64();
            Ok((start, at(tick + 1)?.as_u64() - start))
        };
        let ((from, old), (to, new)) = (span(&self.clock)?, span(next)?);
        // Rounded up, so that a note which has begun does not begin again.
        let within = (position.as_u64().saturating_sub(from) * new).div_ceil(old.max(1));
        Ok(PlanPosition::new(to + within))
    }

    /// Invert the active tempo map for a given musical frame offset.
    pub fn position(&self, frame: FrameCount) -> Result<SongTick, JobError> {
        let (end, end_tick) = self.last();
        if frame.as_u64() >= end {
            return Ok(end_tick);
        }
        self.tick_at(PlanPosition::new(frame.as_u64()))
    }

    /// The last tick at or before a position inside what can play.
    fn tick_at(&self, position: PlanPosition) -> Result<SongTick, JobError> {
        let mut lower = 0;
        let mut upper = self.last().1.as_u64();
        while upper.saturating_sub(lower) > 1 {
            let mid = lower + (upper - lower) / 2;
            let at = self
                .clock
                .position_of(MusicalTick::new(mid))
                .map_err(rendering)?;
            if at <= position {
                lower = mid;
            } else {
                upper = mid;
            }
        }
        Ok(SongTick::new(lower))
    }
}
