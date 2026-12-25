//! Live notes played on top of the loop.
use super::*;

impl PatternLoopPlayback {
    /// Trigger a live monitored key press independently of sequenced pattern gates.
    /// Never fails playback or erases captured input if voice admission or key range refuses.
    pub fn monitor_note_on(
        &mut self,
        key: MidiNote,
        velocity: NoteVelocity,
    ) -> MonitorDispatchOutcome {
        let rate = self.clock.rate();
        if let Some(pending) = self.pending_replacement.as_mut()
            && pending.fading
        {
            return pending.monitor_note_on(key, velocity, rate);
        }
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

    /// Release a live monitored key press independently of sequenced pattern gates.
    pub fn monitor_note_off(&mut self, key: MidiNote) -> MonitorDispatchOutcome {
        let rate = self.clock.rate();
        if let Some(pending) = self.pending_replacement.as_mut()
            && pending.fading
        {
            return pending.monitor_note_off(key, rate);
        }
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

    /// Release all currently held live monitored keys without affecting sequenced loop playback.
    pub fn monitor_panic(&mut self) -> Result<(), JobError> {
        self.queue_all_monitored_releases(self.stream.clock())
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

    pub(super) fn queue_all_monitored_releases(&mut self, at: SampleTime) -> Result<(), JobError> {
        let active = std::mem::take(&mut self.active_monitor);
        for (key, count) in active {
            for _ in 0..count {
                self.pending_monitor_releases.push(key);
            }
        }
        self.flush_pending_releases(at)
    }
}
