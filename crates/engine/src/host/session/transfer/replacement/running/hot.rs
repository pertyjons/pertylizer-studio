//! Exact-boundary fresh-owner exchange, fixed one-quantum fade and terminal custody.
use super::{RunningReset, RunningStage, SessionAudio, SessionSnapshot};
use crate::{
    host::session::{
        PlaybackState,
        transfer::replacement::{
            PlanReplacementError, PlanReplacementOutcome, PlanReplacementRefusal,
            PreparedPlanReplacement,
        },
    },
    observe::ObservationSubscriptions,
    render::AudioBlockMut,
    schedule::ScheduledRenderError,
    time::{FrameCount, QUANTUM_FRAMES},
};

impl SessionAudio {
    /// Output frames still belonging to the old owner before the requested B.
    pub fn frames_until_running_boundary(
        &self,
        candidate: &PreparedPlanReplacement,
    ) -> Result<FrameCount, PlanReplacementRefusal> {
        let at = candidate.running.anchor.time();
        if candidate.id.generation != self.origin.generation || candidate.epoch != self.origin.epoch
        {
            return Err(PlanReplacementRefusal::Origin);
        }
        if candidate.prepared_from_table != self.origin.table {
            return Err(PlanReplacementRefusal::Origin);
        }
        if self.clock() > at {
            return Err(PlanReplacementRefusal::LateRunningBoundary {
                at,
                clock: self.clock(),
            });
        }
        let distance = at
            .as_u64()
            .checked_sub(self.clock().as_u64())
            .ok_or(PlanReplacementRefusal::Carry)?;
        let carry = u64::try_from(self.renderer.carry_frames())
            .map_err(|_| PlanReplacementRefusal::Carry)?;
        distance
            .checked_add(carry)
            .map(FrameCount::new)
            .ok_or(PlanReplacementRefusal::Carry)
    }

    fn running_refusal(
        &self,
        candidate: &PreparedPlanReplacement,
    ) -> Option<PlanReplacementRefusal> {
        let reset = &candidate.running;
        if candidate.id.generation != self.origin.generation || candidate.epoch != self.origin.epoch
        {
            return Some(PlanReplacementRefusal::Origin);
        }
        if self.runtime.closed || self.fault.is_some() || self.running_transition {
            return Some(PlanReplacementRefusal::Unavailable);
        }
        if self.runtime.held != 0 || self.runtime.serial != candidate.command_watermark {
            return Some(PlanReplacementRefusal::CommandsChanged);
        }
        if self.origin.table != candidate.prepared_from_table {
            return Some(PlanReplacementRefusal::Origin);
        }
        if self.runtime.state != PlaybackState::Playing(reset.expected_anchor) {
            return Some(PlanReplacementRefusal::PositionChanged);
        }
        if self.clock() > reset.anchor.time() {
            return Some(PlanReplacementRefusal::LateRunningBoundary {
                at: reset.anchor.time(),
                clock: self.clock(),
            });
        }
        if self.clock() != reset.anchor.time() || self.renderer.carry_frames() != 0 {
            return Some(PlanReplacementRefusal::Carry);
        }
        if self.renderer.has_readmission_obligations()
            || self.runtime.adopted_slot.is_some()
            || !self.runtime.scheduler.activation_exchange_empty()
        {
            return Some(PlanReplacementRefusal::NoteObligations);
        }
        None
    }

    /// Begin only at B. On success the returned owning box is Fading, not complete;
    /// render through `render_running_replacement` and retain it until an outcome exists.
    /// `observers` go over to the new plan with the sound. A refused sound leaves them.
    pub fn begin_running_replacement(
        &mut self,
        mut candidate: Box<PreparedPlanReplacement>,
        observers: Option<&mut ObservationSubscriptions>,
    ) -> Result<Box<PreparedPlanReplacement>, (Box<PreparedPlanReplacement>, PlanReplacementError)>
    {
        if candidate.outcome.is_some() || candidate.running.stage != RunningStage::Ready {
            return Err((candidate, PlanReplacementError::State));
        }
        if let Ok(frames) = self.frames_until_running_boundary(&candidate)
            && frames.as_u64() != 0
        {
            // The owning value remains Ready; a timely host can wait without re-preparing.
            return Err((candidate, PlanReplacementError::State));
        }
        if let Some(refusal) = self.running_refusal(&candidate) {
            candidate.outcome = Some(PlanReplacementOutcome::Refused(refusal));
            return Ok(candidate);
        }
        candidate.running.stage = RunningStage::Fading;
        // Keep every fresh-generation serial/epoch/table and initial adoption debt.
        self.runtime.parameters.cancel_all();
        candidate.audio.renderer.inherit_input(&self.renderer);
        if let Some(lfos) = candidate.running.lfos.as_ref() {
            (candidate.audio.renderer).inherit_lfos(&self.renderer, lfos);
        }
        core::mem::swap(self, &mut candidate.audio);
        // Retain the old take with the installed owner until explicit cold removal.
        self.running_transition = true;
        if let Some(observers) = observers {
            observers.follow_plan(self.plan_id());
        }
        Ok(candidate)
    }

    /// The faded owner is never rendered again. Off-thread collection destroys it.
    fn retire_faded(&mut self) -> Result<(), ScheduledRenderError> {
        if self.runtime.closed
            || self.fault.is_some()
            || self.renderer.has_readmission_obligations()
        {
            return Err(ScheduledRenderError::RunningReplacementState);
        }
        self.runtime.closed = true;
        self.runtime.state = PlaybackState::Unavailable;
        Ok(())
    }

    fn interrupt_running(
        &mut self,
        candidate: &mut PreparedPlanReplacement,
        error: ScheduledRenderError,
    ) {
        if self.fault.is_none() {
            self.fault = Some(error);
        }
        self.finish_interrupted_reset(candidate);
    }

    fn finish_interrupted_reset(&mut self, candidate: &mut PreparedPlanReplacement) {
        self.runtime.parameters.cancel_all();
        candidate.audio.runtime.parameters.cancel_all();
        self.running_transition = false;
        self.runtime.closed = true;
        self.runtime.state = PlaybackState::Unavailable;
        candidate.audio.runtime.closed = true;
        candidate.audio.runtime.state = PlaybackState::Unavailable;
        candidate.running.stage = RunningStage::Complete;
        candidate.outcome = Some(PlanReplacementOutcome::Interrupted(SessionSnapshot {
            clock: self.clock(),
            playback: self.runtime.state,
        }));
    }

    /// Terminate a begun reset after the host has fenced rendering. This renders nothing.
    /// Both owners remain held until the ordinary replacement collector accepts the packet.
    /// The outcome clock is the renderer clock, which can lead emitted output
    /// while the interrupted quantum still has carry. `observers` end with it.
    pub fn interrupt_running_reset_after_quiescence(
        &mut self,
        candidate: &mut PreparedPlanReplacement,
        observers: Option<&mut ObservationSubscriptions>,
    ) -> Result<(), PlanReplacementError> {
        if !self.is_fading(candidate) {
            return Err(PlanReplacementError::State);
        }
        if let Some(observers) = observers {
            observers.end();
        }
        self.finish_interrupted_reset(candidate);
        Ok(())
    }

    /// While Fading use only this entry. Failure silences the whole supplied outer block,
    /// closes the installed owner, ends `observers` and retains both owners. Taps report
    /// the successor before the fade gain; the outgoing plan is not observed.
    pub fn render_running_replacement(
        &mut self,
        candidate: &mut PreparedPlanReplacement,
        mut output: AudioBlockMut<'_>,
        mut observers: Option<&mut ObservationSubscriptions>,
    ) -> Result<(), ScheduledRenderError> {
        let result = if self.is_fading(candidate) {
            self.render_running_inner(candidate, &mut output, observers.as_deref_mut())
        } else {
            Err(ScheduledRenderError::RunningReplacementState)
        };
        if let Err(error) = result {
            output.silence();
            if let Some(observers) = observers {
                observers.end();
            }
            if candidate.control.origin == self.origin
                && candidate.running.stage != RunningStage::Ready
            {
                self.interrupt_running(candidate, error);
            } else {
                // Another owner's candidate must not be changed through this one.
                self.runtime.parameters.cancel_all();
                self.fault = Some(error);
                self.runtime.closed = true;
            }
        }
        result
    }

    /// Whether `candidate` is this owner's own replacement and still fades in.
    fn is_fading(&self, candidate: &PreparedPlanReplacement) -> bool {
        self.running_transition
            && candidate.running.stage == RunningStage::Fading
            && candidate.outcome.is_none()
            && candidate.control.origin == self.origin
    }

    fn render_running_inner(
        &mut self,
        candidate: &mut PreparedPlanReplacement,
        output: &mut AudioBlockMut<'_>,
        mut observers: Option<&mut ObservationSubscriptions>,
    ) -> Result<(), ScheduledRenderError> {
        self.renderer.validate_output(output)?;
        if self.runtime.closed || self.fault.is_some() {
            return Err(ScheduledRenderError::RunningReplacementState);
        }
        let reset = &mut candidate.running;
        let quantum = QUANTUM_FRAMES as usize;
        let faded = usize::try_from(reset.faded.as_u64())
            .map_err(|_| ScheduledRenderError::RunningReplacementState)?;
        let left = quantum
            .checked_sub(faded)
            .ok_or(ScheduledRenderError::RunningReplacementState)?;
        let frames = output.frames().min(left);
        let channels = output.layout().channels();
        let samples = frames
            .checked_mul(channels)
            .ok_or(ScheduledRenderError::RunningReplacementState)?;
        let old_samples = reset
            .scratch
            .get_mut(..samples)
            .ok_or(ScheduledRenderError::RunningReplacementState)?;
        let old = output
            .with_scratch(old_samples, frames)
            .map_err(|_| ScheduledRenderError::RunningReplacementState)?;
        candidate.audio.render(old)?;
        let mut head = output
            .window(0, frames)
            .ok_or(ScheduledRenderError::RunningReplacementState)?;
        self.render_owned_observed(head.reborrow(), observers.as_deref_mut())?;
        blend(reset, &mut head, faded)?;
        reset.faded = FrameCount::new(
            u64::try_from(faded + frames)
                .map_err(|_| ScheduledRenderError::RunningReplacementState)?,
        );
        if faded + frames == quantum {
            candidate.audio.retire_faded()?;
            reset.stage = RunningStage::Complete;
            self.running_transition = false;
            candidate.outcome = Some(PlanReplacementOutcome::Installed(SessionSnapshot {
                clock: self.clock(),
                playback: self.runtime.state,
            }));
        }
        if frames < output.frames() {
            let tail = output
                .window(frames, output.frames() - frames)
                .ok_or(ScheduledRenderError::RunningReplacementState)?;
            self.render_owned_observed(tail, observers)?;
        }
        Ok(())
    }
}

fn blend(
    reset: &RunningReset,
    head: &mut AudioBlockMut<'_>,
    faded: usize,
) -> Result<(), ScheduledRenderError> {
    let frames = head.frames();
    let channels = head.layout().channels();
    let mixed = head.samples_mut();
    for frame in 0..frames {
        let step = u16::try_from(faded + frame + 1)
            .map_err(|_| ScheduledRenderError::RunningReplacementState)?;
        let total = u16::try_from(QUANTUM_FRAMES)
            .map_err(|_| ScheduledRenderError::RunningReplacementState)?;
        if step == total {
            // Preserve the successor's endpoint bits, including signed zero.
            continue;
        }
        let gain = f32::from(step) / f32::from(total);
        for channel in 0..channels {
            let index = frame * channels + channel;
            let old = reset
                .scratch
                .get(index)
                .copied()
                .ok_or(ScheduledRenderError::RunningReplacementState)?;
            let value = mixed
                .get_mut(index)
                .ok_or(ScheduledRenderError::RunningReplacementState)?;
            *value = old * (1.0 - gain) + *value * gain;
        }
    }
    Ok(())
}
