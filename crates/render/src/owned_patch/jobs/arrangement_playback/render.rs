//! Renders blocks of the arrangement.
use super::*;

/// Outcome of a single streamed `ArrangementPlayback::render` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ArrangementProgress {
    /// Current musical playhead corresponding to rendered output.
    pub position: SongTick,
    /// `true` once a non-looping arrangement has finished draining its final frames.
    pub finished: bool,
    /// Reports when a queued running replacement finished installing or was refused.
    pub replacement: Option<ReplacementStatus>,
}

impl ArrangementPlayback {
    /// Render the next stereo block into an even-length interleaved stereo slice.
    pub fn render(
        &mut self,
        samples: &mut [f32],
        repeat: bool,
    ) -> Result<ArrangementProgress, JobError> {
        if !samples.len().is_multiple_of(2) {
            return Err(rendering(
                "Stereo render buffer must have an even sample count",
            ));
        }
        if self.finished {
            samples.fill(0.0);
            return Ok(ArrangementProgress {
                position: self.end_tick,
                finished: true,
                replacement: None,
            });
        }
        let total_frames = samples.len() / 2;
        let mut offset = 0;
        let mut replacement_event = None;

        while offset < total_frames {
            self.try_dispatch_requested_seek()?;
            let remaining = total_frames - offset;

            // Handle exact arrangement end (sample-accurate non-drifting loop wrap or exact stop)
            // before pulling any samples beyond `self.end_frame`.
            if self.pending_replacement.is_none()
                && self.pending_jump.is_none()
                && self.requested_seek.is_none()
                && self.audio_frames_pulled >= self.active_origin_output
                && self.current_musical_frame(self.audio_frames_pulled) >= self.end_frame.as_u64()
            {
                if !repeat {
                    self.finished = true;
                    samples[offset * 2..].fill(0.0);
                    break;
                }
                // Discard any overshoot frames remaining in the current quantum's output carry
                // so the next loop pass begins at frame 0 immediately after `end_frame - 1`.
                let carry = self
                    .audio
                    .clock()
                    .as_u64()
                    .saturating_add(u64::from(QUANTUM_FRAMES))
                    .saturating_sub(self.audio_frames_pulled);
                if carry > 0 {
                    let carry_usize = usize::try_from(carry).map_err(|_| JobError::State)?;
                    self.discard_meters(carry_usize);
                    let mut discard = [0.0f32; QUANTUM_FRAMES as usize * 2];
                    let block = AudioBlockMut::new(
                        &mut discard[..carry_usize * 2],
                        carry_usize,
                        ChannelLayout::Stereo,
                    )
                    .map_err(rendering)?;
                    self.audio
                        .render_observed(block, self.observers.as_mut())
                        .map_err(rendering)?;
                    self.audio_frames_pulled = self
                        .audio_frames_pulled
                        .checked_add(carry)
                        .ok_or(JobError::Limit("playback frames"))?;
                    self.drain_completed()?;
                }
                let at = SampleTime::new(align_up_quantum(self.audio.clock().as_u64())?);
                let mut cmd = self
                    .control
                    .prepare_play_at(at, PlanPosition::ZERO)
                    .map_err(rendering)?;
                if let Err(error) = self.apply_overrides_to_play_command(&mut cmd) {
                    let _ = self.control.cancel(cmd);
                    return Err(error);
                }
                self.audio
                    .enqueue(cmd)
                    .map_err(|(_, error)| rendering(error))?;
                self.active_origin_output = self.audio_frames_pulled;
                self.active_start_frame = 0;
                self.pending_jump = None;
                continue;
            }

            // Render either through an active running replacement or the ordinary audio owner.
            let fading = self.pending_replacement.as_ref().is_some_and(|p| p.fading);
            let chunk_frames = if let Some(pending) = self.pending_replacement.as_mut() {
                if !pending.fading {
                    match self.audio.frames_until_running_boundary(&pending.candidate) {
                        Ok(wait) if wait.as_u64() > 0 => {
                            let step = usize::try_from(wait.as_u64())
                                .unwrap_or(remaining)
                                .min(remaining)
                                .min(QUANTUM_FRAMES as usize);
                            let slice = &mut samples[offset * 2..(offset + step) * 2];
                            let block = AudioBlockMut::new(slice, step, ChannelLayout::Stereo)
                                .map_err(rendering)?;
                            self.audio
                                .render_observed(block, self.observers.as_mut())
                                .map_err(rendering)?;
                            step
                        }
                        Ok(_) | Err(_) => {
                            let fade_start_musical =
                                if self.audio_frames_pulled >= self.active_origin_output {
                                    self.current_musical_frame(self.audio_frames_pulled)
                                } else {
                                    0
                                };
                            let mut pending =
                                self.pending_replacement.take().ok_or(JobError::State)?;
                            let candidate = if let Some(observers) = self.observers.as_mut() {
                                match self.audio.begin_running_replacement_observed(
                                    pending.candidate,
                                    observers,
                                ) {
                                    Ok(cand) => cand,
                                    Err((cand, error)) => {
                                        let _ = self.control.cancel_replacement(cand);
                                        return Err(rendering(error));
                                    }
                                }
                            } else {
                                match self.audio.begin_running_replacement(pending.candidate) {
                                    Ok(cand) => cand,
                                    Err((cand, error)) => {
                                        let _ = self.control.cancel_replacement(cand);
                                        return Err(rendering(error));
                                    }
                                }
                            };
                            pending.candidate = candidate;
                            if pending.candidate.outcome().is_some() {
                                replacement_event = Some(self.finish_replacement(pending)?);
                                0
                            } else {
                                pending.fading = true;
                                pending.fade_remaining = QUANTUM_FRAMES as usize;
                                pending.fade_musical_pos = fade_start_musical;
                                self.pending_replacement = Some(pending);
                                0
                            }
                        }
                    }
                } else {
                    // Render only through fade completion AND never emit samples past the
                    // successor's exclusive `end_frame` (e.g., if the edit shortened the song).
                    let allowed_before_end = pending
                        .end_frame
                        .as_u64()
                        .saturating_sub(pending.fade_musical_pos);
                    let emit_step = if allowed_before_end == 0 {
                        0
                    } else {
                        remaining
                            .min(pending.fade_remaining.max(1))
                            .min(usize::try_from(allowed_before_end).unwrap_or(remaining))
                    };
                    if emit_step > 0 {
                        let slice = &mut samples[offset * 2..(offset + emit_step) * 2];
                        let block = AudioBlockMut::new(slice, emit_step, ChannelLayout::Stereo)
                            .map_err(rendering)?;
                        if let Some(observers) = self.observers.as_mut() {
                            self.audio
                                .render_running_replacement_observed(
                                    &mut pending.candidate,
                                    block,
                                    observers,
                                )
                                .map_err(rendering)?;
                        } else {
                            self.audio
                                .render_running_replacement(&mut pending.candidate, block)
                                .map_err(rendering)?;
                        }
                        pending.fade_remaining = pending.fade_remaining.saturating_sub(emit_step);
                        pending.fade_musical_pos = pending
                            .fade_musical_pos
                            .saturating_add(u64::try_from(emit_step).map_err(|_| JobError::State)?);
                    }
                    // If the fade reached or passed `pending.end_frame`, drain the remaining
                    // overshoot fade frames into stack scratch so installation finishes cleanly
                    // without exposing samples beyond `pending.end_frame`.
                    let mut discarded_fade = 0u64;
                    if pending.fade_remaining > 0
                        && pending.fade_musical_pos >= pending.end_frame.as_u64()
                    {
                        let discard_frames = pending.fade_remaining;
                        let mut discard = [0.0f32; QUANTUM_FRAMES as usize * 2];
                        let block = AudioBlockMut::new(
                            &mut discard[..discard_frames * 2],
                            discard_frames,
                            ChannelLayout::Stereo,
                        )
                        .map_err(rendering)?;
                        if let Some(observers) = self.observers.as_mut() {
                            self.audio
                                .render_running_replacement_observed(
                                    &mut pending.candidate,
                                    block,
                                    observers,
                                )
                                .map_err(rendering)?;
                        } else {
                            self.audio
                                .render_running_replacement(&mut pending.candidate, block)
                                .map_err(rendering)?;
                        }
                        pending.fade_remaining = 0;
                        discarded_fade =
                            u64::try_from(discard_frames).map_err(|_| JobError::State)?;
                    }
                    let completed = pending.candidate.outcome().is_some();
                    if emit_step > 0 {
                        self.meter_chunk(&samples[offset * 2..(offset + emit_step) * 2], true);
                    }
                    if completed {
                        let pending = self.pending_replacement.take().ok_or(JobError::State)?;
                        replacement_event = Some(self.finish_replacement(pending)?);
                    }
                    if discarded_fade > 0 {
                        self.audio_frames_pulled = self
                            .audio_frames_pulled
                            .checked_add(discarded_fade)
                            .ok_or(JobError::Limit("playback frames"))?;
                    }
                    emit_step
                }
            } else {
                // Bound chunk to one quantum, priming boundary, pending seek boundary, or exact end.
                let mut step = remaining.min(QUANTUM_FRAMES as usize);
                if self.audio_frames_pulled < self.active_origin_output {
                    let prime_left = self.active_origin_output - self.audio_frames_pulled;
                    step = step.min(usize::try_from(prime_left).unwrap_or(step));
                } else if let Some((jump_output, jump_frame)) = self.pending_jump
                    && self.audio_frames_pulled < jump_output
                {
                    let jump_left = jump_output - self.audio_frames_pulled;
                    let current = self.current_musical_frame(self.audio_frames_pulled);
                    let frames_left = self.end_frame.as_u64().saturating_sub(current);
                    if frames_left == 0 {
                        // Already at `end_frame`: discard remaining carry into scratch before
                        // taking the jump so we never emit samples past the exclusive song end.
                        let discard_usize =
                            usize::try_from(jump_left).map_err(|_| JobError::State)?;
                        self.discard_meters(discard_usize);
                        let mut discard = [0.0f32; QUANTUM_FRAMES as usize * 2];
                        let block = AudioBlockMut::new(
                            &mut discard[..discard_usize * 2],
                            discard_usize,
                            ChannelLayout::Stereo,
                        )
                        .map_err(rendering)?;
                        self.audio
                            .render_observed(block, self.observers.as_mut())
                            .map_err(rendering)?;
                        self.audio_frames_pulled = self
                            .audio_frames_pulled
                            .checked_add(jump_left)
                            .ok_or(JobError::Limit("playback frames"))?;
                        self.drain_completed()?;
                        self.clear_mixer_levels();
                        self.active_origin_output = jump_output;
                        self.active_start_frame = jump_frame;
                        self.pending_jump = None;
                        continue;
                    }
                    step = step.min(usize::try_from(jump_left.min(frames_left)).unwrap_or(step));
                } else if self.pending_jump.is_none() && self.requested_seek.is_none() {
                    let current = self.current_musical_frame(self.audio_frames_pulled);
                    let frames_left = self.end_frame.as_u64().saturating_sub(current);
                    if frames_left > 0 {
                        step = step.min(usize::try_from(frames_left).unwrap_or(step));
                    }
                }
                let slice = &mut samples[offset * 2..(offset + step) * 2];
                let block =
                    AudioBlockMut::new(slice, step, ChannelLayout::Stereo).map_err(rendering)?;
                self.audio
                    .render_observed(block, self.observers.as_mut())
                    .map_err(rendering)?;
                step
            };

            if chunk_frames > 0 && !fading {
                self.meter_chunk(&samples[offset * 2..(offset + chunk_frames) * 2], fading);
            }
            offset += chunk_frames;
            self.audio_frames_pulled = self
                .audio_frames_pulled
                .checked_add(u64::try_from(chunk_frames).map_err(|_| JobError::State)?)
                .ok_or(JobError::Limit("playback frames"))?;
            self.drain_completed()?;

            if let Some((jump_output, jump_frame)) = self.pending_jump
                && self.audio_frames_pulled >= jump_output
            {
                self.clear_mixer_levels();
                self.active_origin_output = jump_output;
                self.active_start_frame = jump_frame;
                self.pending_jump = None;
            }
            if !repeat
                && self.pending_replacement.is_none()
                && self.pending_jump.is_none()
                && self.requested_seek.is_none()
                && self.audio_frames_pulled >= self.active_origin_output
                && self.current_musical_frame(self.audio_frames_pulled) >= self.end_frame.as_u64()
            {
                self.finished = true;
                if offset < total_frames {
                    samples[offset * 2..].fill(0.0);
                }
                break;
            }
        }

        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(rendering("Streaming arrangement produced non-finite audio"));
        }
        let position = if self.finished {
            self.end_tick
        } else {
            let musical = self
                .current_musical_frame(self.audio_frames_pulled)
                .min(self.end_frame.as_u64());
            self.position(FrameCount::new(musical))?
        };
        Ok(ArrangementProgress {
            position,
            finished: self.finished,
            replacement: replacement_event,
        })
    }
}
