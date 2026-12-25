//! Queues sequenced edges and tracks their outcomes.
use super::*;

/// Checked monotonic per-source event serial for [`AuditionId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[must_use]
pub(super) struct EventSerial(u64);

impl EventSerial {
    pub(super) fn next(self) -> Result<Self, JobError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(JobError::Limit("pattern loop event serial overflow"))
    }

    pub(super) const fn as_u64(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PendingOutcome {
    pub(super) id: AuditionId,
    pub(super) source: LoopEventSource,
    pub(super) key: MidiNote,
}

pub(super) enum QueueOutcome {
    Queued(AuditionId),
    Capacity,
}

impl PatternLoopPlayback {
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
        key: MidiNote,
        target_onset: AuditionId,
    ) -> Result<QueueOutcome, JobError> {
        let next = self.seq_serial.next()?;
        let id = AuditionId::new(self.seq_source, next.as_u64()).map_err(rendering)?;
        let input = Midi1Input::from_bytes([0x80, key.as_u8(), 0]).map_err(rendering)?;
        match self.stream.queue_release_for(id, at, input, target_onset) {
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

    pub(super) fn flush_pending_releases(&mut self, at: SampleTime) -> Result<(), JobError> {
        let mut seq_error = None;
        while let Some(&(key, onset_id)) = self.pending_seq_releases.last() {
            match self.try_queue_seq_release(at, key, onset_id) {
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
        for note in self.sounding_seq.drain(..) {
            self.pending_seq_releases
                .push((note.mapped_key, note.onset_id));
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
