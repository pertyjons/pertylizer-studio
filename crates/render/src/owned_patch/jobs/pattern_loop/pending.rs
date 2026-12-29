//! A replacement program that waits to take over.
use super::*;

pub(super) struct PendingPatternReplacement {
    pub(super) stream: LiveInputStream,
    pub(super) plan: CompiledPlan,
    pub(super) host: HostProfile,
    pub(super) limits: NativeLimits,
    pub(super) observation: ObservationMap,
    pub(super) obs_handoff: Option<ObservationHandoff>,
    pub(super) obs_refused: bool,
    pub(super) obs_warning: Option<String>,
    pub(super) snapshot: ProjectSnapshot,
    /// Freshly compiled clock retargeted lazily at fade start against the live `self.clock`
    /// so intervening `record_consumed_frames`, `set_calibrated_offset`, `stop_playback`, or
    /// `panic` calls are never overwritten.
    pub(super) pending_retarget_clock: Option<LoopClock>,
    pub(super) tracks_full_pattern: bool,
    pub(super) pass_varying: bool,
    pub(super) range: KeyRange,
    pub(super) transpose: Semitones,
    pub(super) tuning: perty_engine::tuning::PreparedTuning,
    pub(super) voices: VoiceCount,
    pub(super) params: LiveParameterTable,
    pub(super) param_warning: Option<String>,
    pub(super) active_overrides: BTreeMap<LiveParameterTarget, ParameterValue>,
    pub(super) seq_source: ConnectionGeneration,
    pub(super) monitor_source: ConnectionGeneration,
    pub(super) seq_serial: EventSerial,
    pub(super) monitor_serial: EventSerial,
    pub(super) pending_outcomes: Vec<PendingOutcome>,
    pub(super) sounding_seq: Vec<SoundingSeqNote>,
    pub(super) pending_seq_releases: Vec<SoundingSeqNote>,
    pub(super) active_monitor: BTreeMap<MidiNote, usize>,
    pub(super) pending_monitor_releases: Vec<MidiNote>,
    pub(super) schedule: CompiledSchedule,
    pub(super) prepared_pass: LoopPassIndex,
    pub(super) fading: bool,
    pub(super) fade_position: usize,
    pub(super) chased_on_fade_start: bool,
    pub(super) chased_at: SampleTime,
    pub(super) next_frame_at: SampleTime,
}

impl PendingPatternReplacement {
    pub(super) fn try_queue_seq(
        &mut self,
        at: SampleTime,
        bytes: [u8; 3],
        key: MidiNote,
        articulation: NoteArticulation,
    ) -> Result<QueueOutcome, JobError> {
        let next = self.seq_serial.next()?;
        let id = AuditionId::new(self.seq_source, next.as_u64()).map_err(rendering)?;
        let input = Midi1Input::from_bytes(bytes).map_err(rendering)?;
        match self.stream.queue_articulated(id, at, input, articulation) {
            Ok(()) => {
                self.seq_serial = next;
                self.pending_outcomes.push(PendingOutcome {
                    id,
                    source: LoopEventSource::Sequencer,
                    key,
                });
                Ok(QueueOutcome::Queued(id))
            }
            Err(LiveInputError::Capacity) => Ok(QueueOutcome::Capacity),
            Err(error) => Err(rendering(error)),
        }
    }

    pub(super) fn try_queue_seq_release(
        &mut self,
        at: SampleTime,
        note: SoundingSeqNote,
    ) -> Result<QueueOutcome, JobError> {
        // The onset can be queued and not played yet. Its release must not come before it.
        let at = at.max(note.onset_at);
        let key = note.mapped_key;
        let next = self.seq_serial.next()?;
        let id = AuditionId::new(self.seq_source, next.as_u64()).map_err(rendering)?;
        let input = Midi1Input::from_bytes([0x80, key.as_u8(), 0]).map_err(rendering)?;
        match self.stream.queue_release_for(id, at, input, note.onset_id) {
            Ok(()) => {
                self.seq_serial = next;
                self.pending_outcomes.push(PendingOutcome {
                    id,
                    source: LoopEventSource::Sequencer,
                    key,
                });
                Ok(QueueOutcome::Queued(id))
            }
            Err(LiveInputError::Capacity) => Ok(QueueOutcome::Capacity),
            Err(error) => Err(rendering(error)),
        }
    }

    pub(super) fn try_queue_monitor(
        &mut self,
        at: SampleTime,
        bytes: [u8; 3],
        key: MidiNote,
    ) -> Result<QueueOutcome, JobError> {
        let next = self.monitor_serial.next()?;
        let id = AuditionId::new(self.monitor_source, next.as_u64()).map_err(rendering)?;
        let input = Midi1Input::from_bytes(bytes).map_err(rendering)?;
        match self.stream.queue(id, at, input) {
            Ok(()) => {
                self.monitor_serial = next;
                self.pending_outcomes.push(PendingOutcome {
                    id,
                    source: LoopEventSource::Monitor,
                    key,
                });
                Ok(QueueOutcome::Queued(id))
            }
            Err(LiveInputError::Capacity) => Ok(QueueOutcome::Capacity),
            Err(error) => Err(rendering(error)),
        }
    }

    pub(super) fn monitor_note_on(
        &mut self,
        key: MidiNote,
        velocity: NoteVelocity,
        rate: DeviceSampleRate,
    ) -> MonitorDispatchOutcome {
        let mapped =
            match mapped_key_for_note(key, self.range, self.transpose, &self.tuning, rate, None) {
                Ok(mapped) => mapped,
                Err(diag) => {
                    return MonitorDispatchOutcome::Refused(monitor_refusal_from_diag(diag));
                }
            };
        let Some(vel_byte) = MidiVelocityByte::from_note_velocity(velocity) else {
            return MonitorDispatchOutcome::Refused(MonitorRefusalReason::SilentVelocity);
        };
        let at = self.stream.clock();
        match self.try_queue_monitor(at, [0x90, mapped.as_u8(), vel_byte.as_u8()], mapped) {
            Ok(QueueOutcome::Queued(_)) => {
                *self.active_monitor.entry(mapped).or_insert(0) += 1;
                MonitorDispatchOutcome::Queued
            }
            Ok(QueueOutcome::Capacity) => {
                MonitorDispatchOutcome::Refused(MonitorRefusalReason::StreamCapacity)
            }
            Err(error) => MonitorDispatchOutcome::Refused(MonitorRefusalReason::EngineError(
                error.to_string(),
            )),
        }
    }

    pub(super) fn monitor_note_off(
        &mut self,
        key: MidiNote,
        rate: DeviceSampleRate,
    ) -> MonitorDispatchOutcome {
        let mapped =
            match mapped_key_for_note(key, self.range, self.transpose, &self.tuning, rate, None) {
                Ok(mapped) => mapped,
                Err(diag) => {
                    return MonitorDispatchOutcome::Refused(monitor_refusal_from_diag(diag));
                }
            };
        if !self.active_monitor.contains_key(&mapped) {
            return MonitorDispatchOutcome::Refused(MonitorRefusalReason::UnmatchedRelease);
        }
        let at = self.stream.clock();
        match self.try_queue_monitor(at, [0x80, mapped.as_u8(), 0], mapped) {
            Ok(QueueOutcome::Queued(_)) => {
                if let Some(count) = self.active_monitor.get_mut(&mapped) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        self.active_monitor.remove(&mapped);
                    }
                }
                MonitorDispatchOutcome::Queued
            }
            Ok(QueueOutcome::Capacity) => {
                if let Some(count) = self.active_monitor.get_mut(&mapped)
                    && *count > 0
                {
                    *count -= 1;
                    if *count == 0 {
                        self.active_monitor.remove(&mapped);
                    }
                    self.pending_monitor_releases.push(mapped);
                }
                MonitorDispatchOutcome::Refused(MonitorRefusalReason::StreamCapacity)
            }
            Err(error) => MonitorDispatchOutcome::Refused(MonitorRefusalReason::EngineError(
                error.to_string(),
            )),
        }
    }

    pub(super) fn flush_pending_releases(&mut self, at: SampleTime) -> Result<(), JobError> {
        let mut seq_error = None;
        while let Some(&note) = self.pending_seq_releases.last() {
            match self.try_queue_seq_release(at, note) {
                Ok(QueueOutcome::Queued(_)) => {
                    let _ = self.pending_seq_releases.pop();
                }
                Ok(QueueOutcome::Capacity) => break,
                Err(error) => {
                    seq_error = Some(error);
                    break;
                }
            }
        }
        let mut mon_error = None;
        while let Some(&key) = self.pending_monitor_releases.last() {
            match self.try_queue_monitor(at, [0x80, key.as_u8(), 0], key) {
                Ok(QueueOutcome::Queued(_)) => {
                    let _ = self.pending_monitor_releases.pop();
                }
                Ok(QueueOutcome::Capacity) => break,
                Err(error) => {
                    mon_error = Some(error);
                    break;
                }
            }
        }
        if let Some(error) = seq_error.or(mon_error) {
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn queue_all_sequenced_releases(&mut self, at: SampleTime) -> Result<(), JobError> {
        // A note that has not been played needs no release. It is never heard. The release of
        // a played note can already be queued for a later frame, and it comes at once as well.
        let now = self.stream.clock();
        self.pending_seq_releases.append(&mut self.sounding_seq);
        self.pending_seq_releases.retain(|note| note.onset_at < now);
        let flushed = self.flush_pending_releases(at);
        self.stream.cut_queued(self.seq_source, |id| {
            self.pending_outcomes.retain(|event| event.id != id);
        });
        flushed
    }

    pub(super) fn queue_all_monitored_releases(&mut self, at: SampleTime) -> Result<(), JobError> {
        let active = std::mem::take(&mut self.active_monitor);
        for (key, count) in active {
            for _ in 0..count {
                self.pending_monitor_releases.push(key);
            }
        }
        self.flush_pending_releases(at)
    }

    pub(super) fn drain_outcomes(&mut self, out: &mut Vec<LoopEventDiagnostic>) {
        let mut idx = 0usize;
        while idx < self.pending_outcomes.len() {
            let pending = self.pending_outcomes[idx];
            if let Some(outcome) = self.stream.take_outcome(pending.id) {
                self.pending_outcomes.swap_remove(idx);
                let reason = match outcome {
                    AuditionOutcome::Executed { .. } => continue,
                    AuditionOutcome::Refused(error) => {
                        LoopEventReason::EngineRefused(error.to_string())
                    }
                    AuditionOutcome::Unsupported => LoopEventReason::UnsupportedMidi,
                    AuditionOutcome::UnmatchedRelease => LoopEventReason::UnmatchedRelease,
                    AuditionOutcome::NotSounded => LoopEventReason::VoiceLimitNotSounded,
                    AuditionOutcome::Cancelled => LoopEventReason::Cancelled,
                };
                out.push(LoopEventDiagnostic {
                    source: pending.source,
                    key: pending.key,
                    reason,
                });
            } else {
                idx += 1;
            }
        }
    }
}
