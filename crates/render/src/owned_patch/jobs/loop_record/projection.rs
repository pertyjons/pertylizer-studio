//! Projects captured input into notes and passes.
use super::super::pattern_loop::LoopPosition;
use super::*;
use perty_project::notes::ClipTick;

#[derive(Debug, Clone, Copy)]
struct ActiveNote {
    source: RecordingSourceId,
    occurrence: RecordedOccurrence,
    pitch: MidiNote,
    velocity: NoteVelocity,
    start_pass_offset: usize,
    seg_start_tick: SongTick,
    seg_attack: bool,
    onset_error: NativeFrameError,
}

struct ProjectedTakeParts {
    passes: Vec<RecordedPassId>,
    segments: Vec<ProjectedLoopSegment>,
    held: Vec<ActiveNote>,
}

fn clamp_nonempty_end(start: SongTick, candidate: SongTick, source_end: SongTick) -> SongTick {
    let clamped = if candidate > source_end {
        source_end
    } else {
        candidate
    };
    if clamped > start {
        clamped
    } else {
        SongTick::new(start.as_u64().saturating_add(1).min(source_end.as_u64()))
    }
}

impl ActiveLoopRecorder {
    pub(crate) fn live_preview(&self) -> Result<LiveTakePreview, JobError> {
        let ProjectedTakeParts {
            passes,
            segments,
            held,
        } = self.build_projection(self.captured_pass_count, false, None)?;
        let held_notes = held
            .into_iter()
            .map(|note| {
                let pass_u64 = u64::try_from(note.start_pass_offset.saturating_add(1))
                    .map_err(|_| JobError::Limit("pass ID overflow"))?;
                let start_pass = RecordedPassId::try_new(pass_u64).map_err(preparation)?;
                Ok(LiveHeldNote {
                    source: note.source,
                    occurrence: note.occurrence,
                    start_pass,
                    start_tick: note.seg_start_tick,
                    pitch: note.pitch,
                    velocity: note.velocity,
                })
            })
            .collect::<Result<Vec<_>, JobError>>()?;
        Ok(LiveTakePreview {
            passes,
            completed_segments: segments,
            held_notes,
            unsupported_events_refused: self.unsupported_events_refused,
            capacity_exhausted: self.capacity_exhausted,
        })
    }

    /// Non-destructive seal: borrows `&self` so a fallible error never destroys the armed take.
    ///
    /// Computes the closing tick from the **same frontier** that drives pass accounting
    /// (audible position when device consumption is active, otherwise producer position),
    /// closing at `source.end()` whenever the seal frontier has reached or passed the final
    /// captured pass (including `MaxPassesReached`).
    pub(crate) fn seal(
        &self,
        reason: LoopRecordSealReason,
        clock: &LoopClock,
    ) -> Result<SealedLoopTake, JobError> {
        let source_start = self.config.arm.source.start();
        let source_end = self.config.arm.source.end();
        let mut pass_count = self.captured_pass_count;
        let seal_tick = if reason == LoopRecordSealReason::MaxPassesReached {
            source_end
        } else {
            let frontier_pos = match clock.input_position()? {
                Some(pos) => pos,
                None => clock.producer_position()?,
            };
            let final_pass = self.base_loop_pass.map(|base| {
                LoopPassIndex::new(
                    base.as_u64()
                        .saturating_add(self.captured_pass_count.saturating_sub(1) as u64),
                )
            });
            match final_pass {
                Some(fp) if frontier_pos.pass() > fp => source_end,
                // Sealed right at a wrap that was counted already.
                Some(fp) if self.last_pass_is_empty(frontier_pos, clock.window().start(), fp) => {
                    pass_count -= 1;
                    source_end
                }
                // If a half-tick-rounded NoteOn opened `final_pass` before the frontier itself
                // crossed the wrap, close at `source_start` (1-tick minimum) rather than using
                // the prior pass's near-`source_end` tick as a whole-pass closure.
                Some(fp) if frontier_pos.pass() < fp => source_start,
                _ => SongTick::new(
                    clock
                        .anchor()
                        .as_u64()
                        .checked_add(frontier_pos.tick().as_u64())
                        .ok_or(JobError::Limit("seal tick overflow"))?,
                ),
            }
        };
        // An input can be ahead of the frontier. The take lasts at least as long as it.
        let latest = (self.events.iter())
            .filter(|event| event.effective_pass() + 1 == pass_count)
            .map(|event| {
                if event.is_wrap_close() {
                    source_end
                } else {
                    event.song_tick
                }
            })
            .max();
        let seal_tick = latest.map_or(seal_tick, |latest| seal_tick.max(latest));
        let ProjectedTakeParts {
            passes, segments, ..
        } = self.build_projection(pass_count, true, Some(seal_tick))?;
        Ok(SealedLoopTake {
            arm: self.config.arm.clone(),
            passes,
            segments,
            unmatched_releases: self.unmatched_releases,
            controllers: self.has_controllers(),
            unsupported_events_refused: self.unsupported_events_refused,
            capacity_exhausted: self.capacity_exhausted,
            sealed_by: reason,
        })
    }

    /// Whether the last counted pass holds nothing: no input, and less than a tick of time,
    /// which no note can express.
    fn last_pass_is_empty(
        &self,
        frontier: LoopPosition,
        start: ClipTick,
        final_pass: LoopPassIndex,
    ) -> bool {
        self.captured_pass_count > 1
            && frontier.pass() == final_pass
            && frontier.tick() == start
            && !self.sources.values().any(|source| {
                (source.fence.and_then(|fence| fence.pass_offset))
                    .is_some_and(|pass| pass + 1 >= self.captured_pass_count)
            })
            && !self
                .events
                .iter()
                .any(|event| event.effective_pass() + 1 >= self.captured_pass_count)
    }

    /// Whether the take has more than notes can express: a pressed pedal, or controller
    /// data that was refused.
    fn has_controllers(&self) -> bool {
        self.unsupported_events_refused > 0
            || self.pedal_refused
            || self.sources.values().any(|source| source.initial_sustain)
            || (self.events.iter())
                .any(|event| matches!(event.kind, RawEventKind::SustainPedal { pressed: true }))
    }

    fn build_projection(
        &self,
        pass_count: usize,
        close_held: bool,
        seal_tick: Option<SongTick>,
    ) -> Result<ProjectedTakeParts, JobError> {
        let mut passes = Vec::with_capacity(pass_count);
        for idx in 0..pass_count {
            let pass_u64 = u64::try_from(idx.saturating_add(1))
                .map_err(|_| JobError::Limit("recorded pass ID overflow"))?;
            passes.push(RecordedPassId::try_new(pass_u64).map_err(preparation)?);
        }
        if pass_count == 0 {
            return Ok(ProjectedTakeParts {
                passes,
                segments: Vec::new(),
                held: Vec::new(),
            });
        }

        let source_start = self.config.arm.source.start();
        let source_end = self.config.arm.source.end();

        // Sort raw events canonically by `(effective_pass, wrap_rank, at, source, serial)`:
        // - Ordinary events in pass `p` have `(p, 0, at, ...)`.
        // - Wrap-end `NoteOff`s (exact frame 0 OR last-half-tick rounded onto pass `p+1`)
        //   have `(p, 1, at, ...)`, so they ALWAYS close pass `p` strictly before ANY pass
        //   `p+1` event — even when a rounded `NoteOn` in pass `p+1` had an earlier `at`.
        let mut sorted = self.events.clone();
        sorted.sort_by_key(|ev| {
            let wrap_rank = u8::from(ev.is_wrap_close());
            (ev.effective_pass(), wrap_rank, ev.at, ev.source, ev.serial)
        });

        let mut sustain_state: BTreeMap<RecordingSourceId, bool> = self
            .sources
            .iter()
            .map(|(&id, s)| (id, s.initial_sustain))
            .collect();
        let mut pre_held: BTreeMap<RecordingSourceId, BTreeSet<MidiNote>> = self
            .sources
            .iter()
            .map(|(&id, s)| (id, s.initial_held_keys.clone()))
            .collect();
        let mut active: BTreeMap<(RecordingSourceId, MidiNote), ActiveNote> = BTreeMap::new();
        let mut segments: Vec<ProjectedLoopSegment> = Vec::new();

        let mut ev_idx = 0usize;
        for pass_offset in 0..pass_count {
            let pass_id = passes[pass_offset];

            // Process all events belonging to `pass_offset`, plus any NoteOff that landed at
            // the exact wrap boundary (or last half-tick rounding to wrap) starting
            // `pass_offset + 1` so the prior pass closes cleanly at `source_end`.
            while ev_idx < sorted.len() {
                let ev = sorted[ev_idx];
                let closes_at_this_pass_end = ev.pass_offset == pass_offset + 1
                    && ev.closes_prior_pass_at_end
                    && matches!(ev.kind, RawEventKind::NoteOff { .. });
                if ev.pass_offset > pass_offset && !closes_at_this_pass_end {
                    break;
                }
                if ev.pass_offset < pass_offset {
                    ev_idx += 1;
                    continue;
                }
                ev_idx += 1;

                let event_tick = if closes_at_this_pass_end {
                    source_end
                } else {
                    ev.song_tick
                };

                match ev.kind {
                    RawEventKind::SustainPedal { pressed } => {
                        sustain_state.insert(ev.source, pressed);
                    }
                    RawEventKind::NoteOff { key } => {
                        if let Some(note) = active.remove(&(ev.source, key)) {
                            let end_tick =
                                clamp_nonempty_end(note.seg_start_tick, event_tick, source_end);
                            segments.push(ProjectedLoopSegment {
                                pass: pass_id,
                                occurrence: note.occurrence,
                                start: note.seg_start_tick,
                                end: end_tick,
                                pitch: note.pitch,
                                velocity: note.velocity,
                                onset_error: note.onset_error,
                                release_error: ev.frame_error,
                                attack: note.seg_attack,
                                continues: false,
                                ending: LoopSegmentEnding::KeyRelease,
                            });
                        } else if let Some(held_set) = pre_held.get_mut(&ev.source) {
                            held_set.remove(&key);
                        }
                    }
                    RawEventKind::NoteOn {
                        key,
                        velocity,
                        occurrence,
                    } => {
                        if let Some(prev) = active.remove(&(ev.source, key)) {
                            let end_tick =
                                clamp_nonempty_end(prev.seg_start_tick, event_tick, source_end);
                            let pedal = sustain_state.get(&ev.source).copied();
                            segments.push(ProjectedLoopSegment {
                                pass: pass_id,
                                occurrence: prev.occurrence,
                                start: prev.seg_start_tick,
                                end: end_tick,
                                pitch: prev.pitch,
                                velocity: prev.velocity,
                                onset_error: prev.onset_error,
                                release_error: ev.frame_error,
                                attack: prev.seg_attack,
                                continues: false,
                                ending: LoopSegmentEnding::SyntheticClosure {
                                    key_held: true,
                                    pedal_held: pedal,
                                },
                            });
                        }
                        active.insert(
                            (ev.source, key),
                            ActiveNote {
                                source: ev.source,
                                occurrence,
                                pitch: key,
                                velocity,
                                start_pass_offset: pass_offset,
                                seg_start_tick: event_tick,
                                seg_attack: true,
                                onset_error: ev.frame_error,
                            },
                        );
                    }
                }
            }

            // First close any active notes whose source was fenced in or before `pass_offset`
            // (honored in BOTH non-final passes, the final pass, and live_preview!).
            let mut remaining_after_fence = BTreeMap::new();
            for ((src, key), note) in active {
                let fence_here = self
                    .sources
                    .get(&src)
                    .and_then(|s| s.fence)
                    .filter(|f| f.pass_offset.is_none_or(|fp| fp <= pass_offset));
                if let Some(fence) = fence_here {
                    // `fence.tick` belongs to `fence.pass_offset`; if a half-tick-rounded NoteOn
                    // projected into a strictly later pass (`fp < pass_offset`), the fence landed
                    // at the boundary entering this pass (`source_start`), never at `source_end`.
                    let raw_fence_tick = if fence.pass_offset == Some(pass_offset) {
                        fence.tick
                    } else {
                        source_start
                    };
                    let fence_end =
                        clamp_nonempty_end(note.seg_start_tick, raw_fence_tick, source_end);
                    let pedal = sustain_state.get(&src).copied();
                    segments.push(ProjectedLoopSegment {
                        pass: pass_id,
                        occurrence: note.occurrence,
                        start: note.seg_start_tick,
                        end: fence_end,
                        pitch: note.pitch,
                        velocity: note.velocity,
                        onset_error: note.onset_error,
                        release_error: NativeFrameError::new(0),
                        attack: note.seg_attack,
                        continues: false,
                        ending: LoopSegmentEnding::SyntheticClosure {
                            key_held: true,
                            pedal_held: pedal,
                        },
                    });
                } else {
                    remaining_after_fence.insert((src, key), note);
                }
            }
            active = remaining_after_fence;

            // Carry unfenced active notes across non-final passes, or close them on final seal.
            if pass_offset + 1 < pass_count {
                let mut next_active = BTreeMap::new();
                for ((src, key), note) in active {
                    segments.push(ProjectedLoopSegment {
                        pass: pass_id,
                        occurrence: note.occurrence,
                        start: note.seg_start_tick,
                        end: source_end,
                        pitch: note.pitch,
                        velocity: note.velocity,
                        onset_error: note.onset_error,
                        release_error: NativeFrameError::new(0),
                        attack: note.seg_attack,
                        continues: true,
                        ending: LoopSegmentEnding::LoopContinuation,
                    });
                    next_active.insert(
                        (src, key),
                        ActiveNote {
                            source: note.source,
                            occurrence: note.occurrence,
                            pitch: note.pitch,
                            velocity: note.velocity,
                            start_pass_offset: note.start_pass_offset,
                            seg_start_tick: source_start,
                            seg_attack: false,
                            onset_error: NativeFrameError::new(0),
                        },
                    );
                }
                active = next_active;
            } else if close_held {
                let close_target = seal_tick
                    .filter(|&t| t >= source_start && t <= source_end)
                    .unwrap_or(source_end);
                for ((src, _), note) in std::mem::take(&mut active) {
                    let end_tick =
                        clamp_nonempty_end(note.seg_start_tick, close_target, source_end);
                    let pedal = sustain_state.get(&src).copied();
                    segments.push(ProjectedLoopSegment {
                        pass: pass_id,
                        occurrence: note.occurrence,
                        start: note.seg_start_tick,
                        end: end_tick,
                        pitch: note.pitch,
                        velocity: note.velocity,
                        onset_error: note.onset_error,
                        release_error: NativeFrameError::new(0),
                        attack: note.seg_attack,
                        continues: false,
                        ending: LoopSegmentEnding::SyntheticClosure {
                            key_held: true,
                            pedal_held: pedal,
                        },
                    });
                }
            }
        }

        let remaining_held: Vec<ActiveNote> = active.into_values().collect();
        Ok(ProjectedTakeParts {
            passes,
            segments,
            held: remaining_held,
        })
    }
}
