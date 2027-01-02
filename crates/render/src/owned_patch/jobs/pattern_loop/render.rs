//! Renders blocks from the running program.
use super::*;

impl PatternLoopPlayback {
    /// Render the next interleaved stereo block of arbitrary even length on the producer thread.
    ///
    /// Flushes any deferred releases first, schedules sequenced pattern and overlay edges at
    /// exact sample offsets (never shortening authored gates and turning stream capacity limits
    /// into diagnostics rather than aborting mid-chunk), advances the stream clock continuously
    /// even when stopped, processes loop wraps without drift, and drains engine event outcomes.
    /// If a fatal render or stream error occurs, the player transitions to a faulted state and
    /// refuses subsequent `render` calls rather than re-queuing partially scheduled chunks.
    pub fn render(&mut self, samples: &mut [f32]) -> Result<PatternLoopProgress, JobError> {
        if self.faulted {
            return Err(rendering(
                "Pattern loop playback faulted; discard and re-prepare",
            ));
        }
        if !samples.len().is_multiple_of(2) {
            return Err(rendering(
                "Stereo render buffer must have an even sample count",
            ));
        }
        let result = self.render_inner(samples);
        if let Some(handover) = &mut self.handover {
            handover.mix(samples);
        }
        if result.is_err() {
            self.faulted = true;
        }
        result
    }

    fn render_inner(&mut self, samples: &mut [f32]) -> Result<PatternLoopProgress, JobError> {
        let max_block = usize::try_from(self.host.capabilities().maximum_block_size().as_u64())
            .map_err(|_| JobError::State)?;
        let quota_total =
            usize::try_from(LIVE_EVENT_QUOTA.get()).map_err(|_| JobError::Limit("event quota"))?;
        let total_frames = samples.len() / 2;
        let mut offset = 0usize;
        let mut wraps_completed = LoopWrapCount::ZERO;
        let mut event_diagnostics = Vec::new();
        let mut pass_diagnostics = Vec::new();

        while offset < total_frames {
            let remaining = total_frames - offset;
            let loop_len = self.clock.loop_frames();
            let producer = self.clock.producer_position()?;
            if self.playing && self.pass_varying && producer.pass != self.prepared_pass {
                match self.build_schedule(&self.snapshot, producer.pass, &self.overlays) {
                    Ok(next_schedule) => {
                        self.install_schedule(next_schedule);
                        self.prepared_pass = producer.pass;
                    }
                    Err(error) => {
                        let diag = PatternPlaybackDiagnostic::PassPreparationFailed {
                            pass: producer.pass,
                            message: error.to_string(),
                        };
                        let fallback =
                            self.build_overlay_only_schedule(&self.overlays, diag.clone())?;
                        self.install_schedule(fallback);
                        self.prepared_pass = producer.pass;
                        pass_diagnostics.push(diag);
                    }
                }
            }
            let frame_in_pass = producer.frame_in_pass;
            let until_wrap =
                usize::try_from(loop_len.as_u64().saturating_sub(frame_in_pass.as_u64()))
                    .unwrap_or(remaining)
                    .max(1);
            let mut chunk = remaining.min(max_block);
            if self.playing {
                chunk = chunk.min(until_wrap);
                if !self.automation.is_empty() {
                    let quantum = u64::from(perty_engine::time::QUANTUM_FRAMES);
                    let left = quantum - self.stream.clock().as_u64() % quantum;
                    chunk = chunk.min(usize::try_from(left).map_err(|_| JobError::State)?);
                }
            }

            // Always flush any previously deferred releases before scheduling new note-ons so
            // freed held cells become available and no release is ever permanently skipped.
            let stream_now = self.stream.clock();
            let stream_base = stream_now.max(self.next_frame_at);
            self.flush_pending_releases(stream_now)?;

            if self.playing {
                let start_idx = self.edges.partition_point(|e| e.frame < frame_in_pass);
                let available_entries = quota_total
                    .saturating_sub(self.pending_outcomes.len())
                    .min(quota_total / 2);
                let chunk_u64 = u64::try_from(chunk).map_err(|_| JobError::State)?;
                let chunk_end = FrameCount::new(
                    frame_in_pass
                        .as_u64()
                        .checked_add(chunk_u64)
                        .ok_or(JobError::Limit("chunk end frame overflow"))?,
                );
                let mut scheduled_in_chunk = if self.chase_after_seek {
                    self.edges[..start_idx]
                        .iter()
                        .filter(|e| e.is_note_on && e.end_frame > frame_in_pass)
                        .count()
                } else {
                    0
                };
                // Chased gates at this frame use ordinary quota diagnostics.
                // Keep later frames out of the chunk until they have their own budget.
                let mut end_idx = start_idx;
                while end_idx < self.edges.len() {
                    let edge = self.edges[end_idx];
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
                // Chase gates spanning a seek once, using the same quota and off-edge
                // identity as ordinary onsets. Edges exactly at the target are scheduled below.
                let first = if std::mem::take(&mut self.chase_after_seek) {
                    self.chased_at = Some(stream_base);
                    0
                } else {
                    start_idx
                };
                for idx in first..end_idx {
                    let mut edge = self.edges[idx];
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
                        match self.try_queue_seq(
                            at,
                            note_on(MidiChannel::CH1, edge.mapped_key, edge.velocity),
                            edge.mapped_key,
                            edge.articulation,
                        )? {
                            QueueOutcome::Queued(onset_id) => {
                                queued_this_chunk += 1;
                                self.sounding_seq.push(SoundingSeqNote {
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
                    } else if let Some(pos) = self.sounding_seq.iter().position(|active| {
                        active.mapped_key == edge.mapped_key
                            && active.start_frame == edge.start_frame
                            && active.end_frame == edge.end_frame
                    }) {
                        let note = self.sounding_seq[pos];
                        if queued_this_chunk >= available_entries {
                            self.sounding_seq.swap_remove(pos);
                            self.pending_seq_releases.push(note);
                            event_diagnostics.push(LoopEventDiagnostic {
                                source: LoopEventSource::Sequencer,
                                key: edge.mapped_key,
                                reason: LoopEventReason::SameFrameQuotaReached,
                            });
                            continue;
                        }
                        match self.try_queue_seq_release(at, note)? {
                            QueueOutcome::Queued(_) => {
                                self.sounding_seq.swap_remove(pos);
                                queued_this_chunk += 1;
                            }
                            QueueOutcome::Capacity => {
                                self.sounding_seq.swap_remove(pos);
                                self.pending_seq_releases.push(note);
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

            let slice = &mut samples[offset * 2..(offset + chunk) * 2];
            let block =
                AudioBlockMut::new(slice, chunk, ChannelLayout::Stereo).map_err(rendering)?;
            let before_pass = self.clock.producer_position()?.pass;
            if self.playing && !self.automation.is_empty() {
                let writes = self
                    .automation
                    .writes(
                        &self.settings.plan,
                        frame_in_pass.as_u64(),
                        loop_len.as_u64(),
                        before_pass != LoopPassIndex::ZERO,
                    )
                    .map_err(rendering)?;
                self.stream
                    .render_automated(block, self.observers.as_mut(), writes)
                    .map_err(rendering)?;
            } else if let Some(observers) = self.observers.as_mut() {
                self.stream
                    .render_observed(block, observers)
                    .map_err(rendering)?;
            } else {
                self.stream.render(block).map_err(rendering)?;
            }
            // Advance loop stream frames immediately once `stream.render` succeeds so
            // `rendered_frames` stays locked to `stream.clock()` even if validation fails.
            let chunk_frames = FrameCount::new(u64::try_from(chunk).map_err(|_| JobError::State)?);
            self.clock.advance_rendered(chunk_frames)?;
            self.next_frame_at = stream_base.checked_add(chunk_frames).map_err(rendering)?;
            self.observe_recording_progress()?;
            self.drain_outcomes(&mut event_diagnostics);

            if slice.iter().any(|s| !s.is_finite()) {
                return Err(rendering(
                    "Non-finite audio sample in pattern loop playback",
                ));
            }
            if self.playing {
                let after_pass = self.clock.producer_position()?.pass;
                wraps_completed = wraps_completed.checked_add(LoopWrapCount::new(
                    after_pass.as_u64().saturating_sub(before_pass.as_u64()),
                ))?;
            }
            offset += chunk;
        }

        Ok(PatternLoopProgress {
            producer: self.clock.producer_position()?,
            audible: self.clock.audible_position()?,
            wraps_completed,
            event_diagnostics,
            pass_diagnostics,
        })
    }
}
