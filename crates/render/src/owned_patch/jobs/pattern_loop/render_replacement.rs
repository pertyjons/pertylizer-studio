//! Renders blocks while a replacement takes over.
use super::*;

impl PatternLoopPlayback {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_replacement_chunk(
        &mut self,
        dest: &mut [f32],
        remaining: usize,
        max_block: usize,
        quota_total: usize,
        wraps_completed: &mut LoopWrapCount,
        event_diagnostics: &mut Vec<LoopEventDiagnostic>,
        pass_diagnostics: &mut Vec<PatternPlaybackDiagnostic>,
    ) -> Result<(usize, bool), JobError> {
        let mut pending = self.pending_replacement.take().ok_or(JobError::State)?;
        let step_result = self.render_replacement_chunk_inner(
            &mut pending,
            dest,
            remaining,
            max_block,
            quota_total,
            wraps_completed,
            event_diagnostics,
            pass_diagnostics,
        );
        match step_result {
            Ok((chunk, true)) => {
                self.finish_replacement(pending)?;
                self.observe_recording_progress()?;
                Ok((chunk, true))
            }
            Ok((chunk, false)) => {
                self.pending_replacement = Some(pending);
                self.observe_recording_progress()?;
                Ok((chunk, false))
            }
            Err(error) => {
                // Always restore `pending` on any error so `interrupt()` / `Drop` can collect
                // its cancellation receipts cleanly rather than dropping an uncancelled stream.
                self.pending_replacement = Some(pending);
                Err(error)
            }
        }
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn render_replacement_chunk_inner(
        &mut self,
        pending: &mut PendingPatternReplacement,
        dest: &mut [f32],
        remaining: usize,
        max_block: usize,
        quota_total: usize,
        wraps_completed: &mut LoopWrapCount,
        event_diagnostics: &mut Vec<LoopEventDiagnostic>,
        pass_diagnostics: &mut Vec<PatternPlaybackDiagnostic>,
    ) -> Result<(usize, bool), JobError> {
        if !pending.fading {
            // Lazily retarget `self.clock` at fade start against the LIVE `self.clock` so any
            // intervening `record_consumed_frames`, `set_calibrated_offset`, `stop_playback`,
            // or `panic` is preserved intact.
            if let Some(compiled_clock) = pending.pending_retarget_clock.take() {
                self.clock = self
                    .clock
                    .retarget_preserving_timeline(compiled_clock, self.playing)?;
            }
            if let Some(observers) = self.observers.as_mut() {
                if pending.obs_refused {
                    observers.end();
                } else if let Some(handoff) = pending.obs_handoff.take()
                    && let Err(error) = observers.handoff(&handoff)
                {
                    observers.end();
                    pending.obs_refused = true;
                    pending.obs_warning =
                        Some(format!("Observation handoff failed at fade start: {error}"));
                }
            }
            pending.fading = true;
            // The successor chases a seek that the incumbent had queued but not played.
            self.keep_unheard_seek();
            pending.fade_position = 0;
        }

        let loop_len = self.clock.loop_frames();
        let producer = self.clock.producer_position()?;
        if self.playing && pending.pass_varying && producer.pass != pending.prepared_pass {
            match compile_schedule(
                &ScheduleContext {
                    pattern: self.pattern,
                    clock: &self.clock,
                    limits: &pending.limits,
                    range: pending.range,
                    transpose: pending.transpose,
                    tuning: &pending.tuning,
                    sample_rate: pending.plan.sample_rate(),
                },
                &pending.snapshot,
                producer.pass,
                &self.overlays,
            ) {
                Ok(next_schedule) => {
                    pending.schedule = next_schedule;
                    pending.prepared_pass = producer.pass;
                }
                Err(error) => {
                    let diag = PatternPlaybackDiagnostic::PassPreparationFailed {
                        pass: producer.pass,
                        message: error.to_string(),
                    };
                    let fallback = compile_overlay_only_schedule(
                        &self.clock,
                        pending.range,
                        pending.transpose,
                        &pending.tuning,
                        &self.overlays,
                        diag.clone(),
                    )?;
                    pending.schedule = fallback;
                    pending.prepared_pass = producer.pass;
                    pass_diagnostics.push(diag);
                }
            }
        }

        let fade_total = QUANTUM_FRAMES as usize;
        let fade_left = fade_total.saturating_sub(pending.fade_position).max(1);
        let frame_in_pass = producer.frame_in_pass;
        let until_wrap = usize::try_from(loop_len.as_u64().saturating_sub(frame_in_pass.as_u64()))
            .unwrap_or(remaining)
            .max(1);
        let mut chunk = remaining.min(max_block).min(fade_left);
        if self.playing {
            chunk = chunk.min(until_wrap);
        }

        // Flush any pending releases on the successor stream before queuing new attacks.
        let pending_now = pending.stream.clock();
        let stream_base = pending_now.max(pending.next_frame_at);
        pending.flush_pending_releases(pending_now)?;

        if self.playing {
            let start_idx = pending
                .schedule
                .edges
                .partition_point(|e| e.frame < frame_in_pass);
            let available_entries = quota_total
                .saturating_sub(pending.pending_outcomes.len())
                .min(quota_total / 2);
            let chunk_u64 = u64::try_from(chunk).map_err(|_| JobError::State)?;
            let chunk_end = FrameCount::new(
                frame_in_pass
                    .as_u64()
                    .checked_add(chunk_u64)
                    .ok_or(JobError::Limit("chunk end frame overflow"))?,
            );
            let chase = !pending.chased_on_fade_start;
            let mut scheduled_in_chunk = if chase {
                pending.schedule.edges[..start_idx]
                    .iter()
                    .filter(|e| e.is_note_on && e.end_frame > frame_in_pass)
                    .count()
            } else {
                0
            };
            let mut end_idx = start_idx;
            while end_idx < pending.schedule.edges.len() {
                let edge = pending.schedule.edges[end_idx];
                let hits_end_boundary =
                    edge.frame == loop_len && chunk_end == loop_len && !edge.is_note_on;
                let inside = edge.frame < chunk_end;
                if !inside && !hits_end_boundary {
                    break;
                }
                if scheduled_in_chunk >= available_entries && edge.frame > frame_in_pass {
                    chunk = usize::try_from(edge.frame.as_u64() - frame_in_pass.as_u64())
                        .unwrap_or(1)
                        .max(1);
                    break;
                }
                scheduled_in_chunk += 1;
                end_idx += 1;
            }
            let final_chunk_u64 = u64::try_from(chunk).map_err(|_| JobError::State)?;
            let final_end = FrameCount::new(
                frame_in_pass
                    .as_u64()
                    .checked_add(final_chunk_u64)
                    .ok_or(JobError::Limit("final chunk end overflow"))?,
            );
            let mut queued_this_chunk = 0usize;
            let first = if chase {
                pending.chased_on_fade_start = true;
                pending.chased_at = stream_base;
                0
            } else {
                start_idx
            };
            for idx in first..end_idx {
                let mut edge = pending.schedule.edges[idx];
                if idx < start_idx {
                    if !edge.is_note_on || edge.end_frame <= frame_in_pass {
                        continue;
                    }
                    edge.frame = frame_in_pass;
                }
                let inside = edge.frame < final_end;
                let hits_end_boundary =
                    final_end == loop_len && edge.frame == loop_len && !edge.is_note_on;
                if !inside && !hits_end_boundary {
                    break;
                }
                let delta = edge.frame.as_u64() - frame_in_pass.as_u64();
                let at = stream_base
                    .checked_add(FrameCount::new(delta))
                    .map_err(rendering)?;
                if edge.is_note_on {
                    if queued_this_chunk >= available_entries {
                        event_diagnostics.push(LoopEventDiagnostic {
                            source: LoopEventSource::Sequencer,
                            key: edge.mapped_key,
                            reason: LoopEventReason::SameFrameQuotaReached,
                        });
                        continue;
                    }
                    match pending.try_queue_seq(
                        at,
                        [0x90, edge.mapped_key.as_u8(), edge.velocity.as_u8()],
                        edge.mapped_key,
                        edge.articulation,
                    )? {
                        QueueOutcome::Queued(onset_id) => {
                            queued_this_chunk += 1;
                            pending.sounding_seq.push(SoundingSeqNote {
                                onset_id,
                                onset_at: at,
                                mapped_key: edge.mapped_key,
                                start_frame: edge.start_frame,
                                end_frame: edge.end_frame,
                            });
                        }
                        QueueOutcome::Capacity => {
                            event_diagnostics.push(LoopEventDiagnostic {
                                source: LoopEventSource::Sequencer,
                                key: edge.mapped_key,
                                reason: LoopEventReason::StreamCapacity,
                            });
                        }
                    }
                } else if let Some(pos) = pending.sounding_seq.iter().position(|active| {
                    active.mapped_key == edge.mapped_key
                        && active.start_frame == edge.start_frame
                        && active.end_frame == edge.end_frame
                }) {
                    let note = pending.sounding_seq[pos];
                    if queued_this_chunk >= available_entries {
                        pending.sounding_seq.swap_remove(pos);
                        pending.pending_seq_releases.push(note);
                        event_diagnostics.push(LoopEventDiagnostic {
                            source: LoopEventSource::Sequencer,
                            key: edge.mapped_key,
                            reason: LoopEventReason::SameFrameQuotaReached,
                        });
                        continue;
                    }
                    match pending.try_queue_seq_release(at, note)? {
                        QueueOutcome::Queued(_) => {
                            pending.sounding_seq.swap_remove(pos);
                            queued_this_chunk += 1;
                        }
                        QueueOutcome::Capacity => {
                            pending.sounding_seq.swap_remove(pos);
                            pending.pending_seq_releases.push(note);
                            event_diagnostics.push(LoopEventDiagnostic {
                                source: LoopEventSource::Sequencer,
                                key: edge.mapped_key,
                                reason: LoopEventReason::StreamCapacity,
                            });
                        }
                    }
                }
            }
        }

        // Render incumbent unobserved into stack scratch and successor observed into dest.
        let mut old_scratch = [0.0_f32; QUANTUM_FRAMES as usize * 2];
        let old_block =
            AudioBlockMut::new(&mut old_scratch[..chunk * 2], chunk, ChannelLayout::Stereo)
                .map_err(rendering)?;
        self.stream.render(old_block).map_err(rendering)?;

        let slice = &mut dest[..chunk * 2];
        let new_block =
            AudioBlockMut::new(slice, chunk, ChannelLayout::Stereo).map_err(rendering)?;
        if let Some(observers) = self.observers.as_mut() {
            pending
                .stream
                .render_observed(new_block, observers)
                .map_err(rendering)?;
        } else {
            pending.stream.render(new_block).map_err(rendering)?;
        }

        // Sample-exact linear Q-frame crossfade from incumbent to successor.
        #[allow(clippy::cast_precision_loss)]
        let denom = fade_total as f32;
        for f in 0..chunk {
            #[allow(clippy::cast_precision_loss)]
            let alpha = (pending.fade_position + f + 1) as f32 / denom;
            let inv = 1.0 - alpha;
            let idx = f * 2;
            slice[idx] = old_scratch[idx] * inv + slice[idx] * alpha;
            slice[idx + 1] = old_scratch[idx + 1] * inv + slice[idx + 1] * alpha;
        }

        let before_pass = self.clock.producer_position()?.pass;
        let chunk_frames = FrameCount::new(u64::try_from(chunk).map_err(|_| JobError::State)?);
        self.clock.advance_rendered(chunk_frames)?;
        pending.next_frame_at = stream_base.checked_add(chunk_frames).map_err(rendering)?;
        self.drain_outcomes(event_diagnostics);
        pending.drain_outcomes(event_diagnostics);

        if slice.iter().any(|s| !s.is_finite()) {
            return Err(rendering(
                "Non-finite audio sample during pattern loop crossfade replacement",
            ));
        }
        if self.playing {
            let after_pass = self.clock.producer_position()?.pass;
            *wraps_completed = wraps_completed.checked_add(LoopWrapCount::new(
                after_pass.as_u64().saturating_sub(before_pass.as_u64()),
            ))?;
        }

        pending.fade_position += chunk;
        let complete = pending.fade_position >= fade_total;
        if complete && self.playing {
            // The successor's first quantum is silent, so a chased note is not heard before
            // the fade is over. A stop before that leaves the seek waiting.
            self.chased_at =
                std::mem::take(&mut self.chase_after_seek).then_some(pending.chased_at);
        }
        Ok((chunk, complete))
    }
}
