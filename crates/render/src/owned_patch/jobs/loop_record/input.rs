//! Accepts input events into the take.
use super::*;

#[derive(Debug, Clone, Copy)]
pub(super) enum RawEventKind {
    NoteOn {
        key: MidiNote,
        velocity: NoteVelocity,
        occurrence: RecordedOccurrence,
    },
    NoteOff {
        key: MidiNote,
    },
    SustainPedal {
        pressed: bool,
    },
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RawCapturedEvent {
    pub(super) at: SampleTime,
    pub(super) source: RecordingSourceId,
    pub(super) serial: u64,
    /// 0-based pass index relative to `base_loop_pass`.
    pub(super) pass_offset: usize,
    /// Musical tick relative to `arm.source` (`[source.start(), source.end())`).
    pub(super) song_tick: SongTick,
    pub(super) frame_error: NativeFrameError,
    /// `true` when the event landed at exact wrap frame (`frame_in_pass == 0`) OR in the
    /// final half-tick rounding onto the wrap boundary (`projected_pass > capture_pass`).
    pub(super) closes_prior_pass_at_end: bool,
    pub(super) kind: RawEventKind,
}

impl RawCapturedEvent {
    /// A release that ends the pass before the wrap it landed on.
    pub(super) const fn is_wrap_close(&self) -> bool {
        self.closes_prior_pass_at_end && matches!(self.kind, RawEventKind::NoteOff { .. })
    }

    /// The pass that the event belongs to.
    pub(super) const fn effective_pass(&self) -> usize {
        if self.is_wrap_close() {
            self.pass_offset.saturating_sub(1)
        } else {
            self.pass_offset
        }
    }
}

impl ActiveLoopRecorder {
    pub(crate) fn push_input(
        &mut self,
        source_id: RecordingSourceId,
        at: SampleTime,
        event: CaptureSourceEvent,
        clock: &LoopClock,
    ) -> Result<CaptureEventDisposition, JobError> {
        // 1. Validate source existence and fence BEFORE any mutation.
        let Some(source) = self.sources.get(&source_id) else {
            return Ok(CaptureEventDisposition::RefusedUnknownSource);
        };
        if source.fence.is_some_and(|fence| at >= fence.at) {
            return Ok(CaptureEventDisposition::RefusedSourceFenced);
        }

        // 2. Count-in: ignore for capture while keeping pre-existing held-key/pedal state clean.
        if at.as_u64() < self.capture_origin.as_u64() {
            if self.config.count_in_frames.as_u64() > 0 {
                // A silent onset presses nothing, here as in the take.
                if let CaptureSourceEvent::NoteOn { velocity, .. } = event
                    && velocity.as_unit().as_normalized().as_f32() <= 0.0
                {
                    return Ok(CaptureEventDisposition::CountInIgnored);
                }
                if let Some(source) = self.sources.get_mut(&source_id) {
                    // Input can come out of order. Only the last state counts.
                    let last = match event {
                        CaptureSourceEvent::NoteOn { key, .. }
                        | CaptureSourceEvent::NoteOff { key } => {
                            Some(source.key_edges.entry(key).or_insert(at))
                        }
                        CaptureSourceEvent::SustainPedal { .. } => {
                            Some(source.pedal_edge.get_or_insert(at))
                        }
                        CaptureSourceEvent::UnsupportedMidi { .. } => None,
                    };
                    if let Some(last) = last {
                        if at < *last {
                            return Ok(CaptureEventDisposition::CountInIgnored);
                        }
                        *last = at;
                    }
                    match event {
                        CaptureSourceEvent::NoteOn { key, .. } => {
                            source.live_pre_held.insert(key);
                        }
                        CaptureSourceEvent::NoteOff { key } => {
                            source.live_pre_held.remove(&key);
                        }
                        CaptureSourceEvent::SustainPedal { pressed } => {
                            source.initial_sustain = pressed;
                        }
                        CaptureSourceEvent::UnsupportedMidi { .. } => {}
                    }
                }
                return Ok(CaptureEventDisposition::CountInIgnored);
            }
            return Ok(CaptureEventDisposition::RefusedBeforeWindow);
        }

        // 3. Reject unsupported MIDI before touching capacity or pass counters.
        if let CaptureSourceEvent::UnsupportedMidi {
            status,
            data1,
            data2,
        } = event
        {
            self.unsupported_events_refused = self.unsupported_events_refused.saturating_add(1);
            return Ok(CaptureEventDisposition::RefusedUnsupportedData {
                status,
                data1,
                data2,
            });
        }

        let presses_pedal = matches!(event, CaptureSourceEvent::SustainPedal { pressed: true });
        // 4. Lateness check against active frontier.
        let frontier_frame = clock.input_time().as_u64();
        let earliest_allowed =
            frontier_frame.saturating_sub(self.config.lateness_allowance.as_u64());
        if at.as_u64() < earliest_allowed {
            let late_by = FrameCount::new(earliest_allowed - at.as_u64());
            self.pedal_refused |= presses_pedal;
            return Ok(CaptureEventDisposition::RefusedLateInput { late_by });
        }

        // 5. Map timestamp using the single certified LoopClock WITHOUT mutating pass counters yet.
        let Ok(mapped) = clock.map_input_timestamp(at) else {
            self.pedal_refused |= presses_pedal;
            return Ok(CaptureEventDisposition::RefusedUnmappableTimestamp);
        };
        let effective_base = self.base_pass(clock)?;
        if mapped.projected_pass() < effective_base {
            return Ok(CaptureEventDisposition::RefusedBeforeWindow);
        }
        let pass_offset_u64 = mapped.projected_pass().as_u64() - effective_base.as_u64();
        let max_passes = u64::try_from(self.config.arm.max_passes.get())
            .map_err(|_| JobError::Limit("max passes conversion"))?;

        // Both exact frame-0 wraps AND last-half-tick roundings onto the next pass's start
        // close a prior pass's held note cleanly at `source_end` without a phantom carry-in.
        let closes_prior_pass_at_end = pass_offset_u64 > 0
            && ((mapped.frame_in_pass().as_u64() == 0 && mapped.tick() == clock.window().start())
                || mapped.projected_pass() > mapped.capture_pass());
        let is_exact_final_wrap_release = matches!(event, CaptureSourceEvent::NoteOff { .. })
            && closes_prior_pass_at_end
            && pass_offset_u64 == max_passes;
        if pass_offset_u64 >= max_passes && !is_exact_final_wrap_release {
            return Ok(CaptureEventDisposition::RefusedPassLimitReached);
        }
        let pass_offset = usize::try_from(pass_offset_u64)
            .map_err(|_| JobError::Limit("pass offset overflow"))?;
        let song_tick = SongTick::new(
            clock
                .anchor()
                .as_u64()
                .checked_add(mapped.tick().as_u64())
                .ok_or(JobError::Limit("captured tick overflow"))?,
        );
        let frame_error = NativeFrameError::new(mapped.frame_error().as_i64());

        // 6. Validate event-specific semantics & reserved-release/segment capacity BEFORE mutating state.
        let total_held = self.total_live_held_notes();
        let max_passes_usize = self.config.arm.max_passes.get();
        // A silent onset and an unmatched release have refusals of their own.
        let edge = match event {
            CaptureSourceEvent::NoteOn { key, velocity }
                if velocity.as_unit().as_normalized().as_f32() > 0.0 =>
            {
                Some(key)
            }
            CaptureSourceEvent::NoteOff { key } => (self.sources.get(&source_id))
                .is_some_and(|source| {
                    source.live_held.contains_key(&key) || source.live_pre_held.contains(&key)
                })
                .then_some(key),
            _ => None,
        };
        // Notes are paired as they arrive and placed by time, so the two must agree.
        if let Some(key) = edge
            && let Some(source) = self.sources.get(&source_id)
            && source.key_edges.get(&key).is_some_and(|&last| at < last)
        {
            return Ok(CaptureEventDisposition::RefusedOutOfOrder);
        }
        let (raw_kind, reported_occurrence, seg_delta, closes_prior_pass_at_end) = match event {
            CaptureSourceEvent::NoteOn { key, velocity } => {
                let norm = velocity.as_unit().as_normalized().as_f32();
                if !norm.is_finite() || norm <= 0.0 {
                    return Ok(CaptureEventDisposition::RefusedSilentVelocity);
                }
                // Reserve 1 raw slot for THIS NoteOn + 1 guaranteed raw slot for its future
                // NoteOff, PLUS worst-case remaining-pass segments (`max_passes - pass_offset`)
                // against `projection_notes` so even notes held across all remaining passes can
                // never exceed `projection_notes` on `SealedLoopTake::project(limits)`.
                let needed_after = self
                    .events
                    .len()
                    .saturating_add(total_held)
                    .saturating_add(2);
                let remaining_passes = max_passes_usize.saturating_sub(pass_offset).max(1);
                let projected_upper_bound = self
                    .completed_segments
                    .saturating_add(self.reserved_held_segments)
                    .saturating_add(remaining_passes);
                if needed_after > self.max_raw_events
                    || projected_upper_bound > self.config.limits.projection_notes.get()
                {
                    self.capacity_exhausted = true;
                    return Ok(CaptureEventDisposition::RefusedCapacityExhausted);
                }
                let Some(source) = self.sources.get_mut(&source_id) else {
                    return Ok(CaptureEventDisposition::RefusedUnknownSource);
                };
                let ordinal_raw = source.next_serial;
                let next_serial = ordinal_raw
                    .checked_add(1)
                    .ok_or(JobError::Limit("occurrence ordinal overflow"))?;
                let ordinal =
                    RecordedOccurrenceOrdinal::try_new(ordinal_raw).map_err(preparation)?;
                let occurrence = RecordedOccurrence::new(source.generation, ordinal);
                source.next_serial = next_serial;
                // The new onset takes over a key that was down before the take.
                source.live_pre_held.remove(&key);
                // If this key was already held on this source, it closes in `pass_offset`
                // (reclaiming its unused future-pass reservations) before opening the new note.
                let mut completed_add = 0usize;
                let mut reserved_sub = 0usize;
                if let Some((_, prev_start_pass)) =
                    source.live_held.insert(key, (occurrence, pass_offset))
                {
                    let prev_reserved = max_passes_usize.saturating_sub(prev_start_pass).max(1);
                    let prev_actual = pass_offset
                        .saturating_sub(prev_start_pass)
                        .saturating_add(1)
                        .min(prev_reserved);
                    completed_add = prev_actual;
                    reserved_sub = prev_reserved;
                }
                (
                    RawEventKind::NoteOn {
                        key,
                        velocity,
                        occurrence,
                    },
                    Some(occurrence),
                    (completed_add, remaining_passes, reserved_sub),
                    false,
                )
            }
            CaptureSourceEvent::NoteOff { key } => {
                let Some(source) = self.sources.get_mut(&source_id) else {
                    return Ok(CaptureEventDisposition::RefusedUnknownSource);
                };
                if let Some((occ, start_pass)) = source.live_held.remove(&key) {
                    // Always admitted: its release slot was reserved when the NoteOn was admitted!
                    // Only redirect a wrap-boundary NoteOff to close the prior pass when its
                    // matching NoteOn actually started in a strictly earlier pass (`start_pass < pass_offset`).
                    // When both onset and release landed on the same wrap boundary (`start_pass == pass_offset`),
                    // keep the NoteOff in `pass_offset` strictly after its own NoteOn.
                    let closes_prior = closes_prior_pass_at_end && start_pass < pass_offset;
                    let release_pass = if closes_prior {
                        pass_offset.saturating_sub(1)
                    } else {
                        pass_offset
                    };
                    let prev_reserved = max_passes_usize.saturating_sub(start_pass).max(1);
                    let actual_segs = release_pass
                        .saturating_sub(start_pass)
                        .saturating_add(1)
                        .min(prev_reserved);
                    (
                        RawEventKind::NoteOff { key },
                        Some(occ),
                        (actual_segs, 0, prev_reserved),
                        closes_prior,
                    )
                } else if source.live_pre_held.contains(&key) {
                    // Check capacity BEFORE mutating `live_pre_held` so a refused retry never
                    // turns into a spurious `RefusedUnmatchedRelease`.
                    if self
                        .events
                        .len()
                        .saturating_add(total_held)
                        .saturating_add(1)
                        > self.max_raw_events
                    {
                        self.capacity_exhausted = true;
                        return Ok(CaptureEventDisposition::RefusedCapacityExhausted);
                    }
                    source.live_pre_held.remove(&key);
                    (
                        RawEventKind::NoteOff { key },
                        None,
                        (0, 0, 0),
                        closes_prior_pass_at_end,
                    )
                } else {
                    self.unmatched_releases = self.unmatched_releases.saturating_add(1);
                    return Ok(CaptureEventDisposition::RefusedUnmatchedRelease);
                }
            }
            CaptureSourceEvent::SustainPedal { pressed } => {
                // Never steal reserved release slots from currently held notes.
                if self
                    .events
                    .len()
                    .saturating_add(total_held)
                    .saturating_add(1)
                    > self.max_raw_events
                {
                    self.capacity_exhausted = true;
                    self.pedal_refused |= pressed;
                    return Ok(CaptureEventDisposition::RefusedCapacityExhausted);
                }
                (
                    RawEventKind::SustainPedal { pressed },
                    None,
                    (0, 0, 0),
                    false,
                )
            }
            CaptureSourceEvent::UnsupportedMidi {
                status,
                data1,
                data2,
            } => {
                self.unsupported_events_refused = self.unsupported_events_refused.saturating_add(1);
                return Ok(CaptureEventDisposition::RefusedUnsupportedData {
                    status,
                    data1,
                    data2,
                });
            }
        };

        // 7. All checks passed: commit pass state, segment reservations, watermark, and event.
        if let Some(key) = edge
            && let Some(source) = self.sources.get_mut(&source_id)
        {
            source.key_edges.insert(key, at);
        }
        if self.base_loop_pass.is_none() {
            self.base_loop_pass = Some(effective_base);
        }
        // A release that closes a pass at its wrap does not open the next one.
        let closes = closes_prior_pass_at_end && matches!(raw_kind, RawEventKind::NoteOff { .. });
        let needed = if closes {
            pass_offset
        } else {
            pass_offset.saturating_add(1)
        };
        if needed > self.captured_pass_count {
            self.captured_pass_count = needed.min(self.config.arm.max_passes.get());
        }
        let (completed_add, reserved_add, reserved_sub) = seg_delta;
        self.completed_segments = self.completed_segments.saturating_add(completed_add);
        self.reserved_held_segments = self
            .reserved_held_segments
            .saturating_sub(reserved_sub)
            .saturating_add(reserved_add);
        if let Some(source) = self.sources.get_mut(&source_id) {
            source.latest_event_at = Some(match source.latest_event_at {
                Some(prev) if prev > at => prev,
                _ => at,
            });
        }

        let serial = self.next_event_serial;
        self.next_event_serial = serial
            .checked_add(1)
            .ok_or(JobError::Limit("capture event serial overflow"))?;

        self.events.push(RawCapturedEvent {
            at,
            source: source_id,
            serial,
            pass_offset,
            song_tick,
            frame_error,
            closes_prior_pass_at_end,
            kind: raw_kind,
        });

        let reported_pass_u64 =
            u64::try_from(needed).map_err(|_| JobError::Limit("recorded pass ID overflow"))?;
        let pass_id = RecordedPassId::try_new(reported_pass_u64).map_err(preparation)?;
        Ok(CaptureEventDisposition::Recorded {
            pass: pass_id,
            occurrence: reported_occurrence,
        })
    }
}
