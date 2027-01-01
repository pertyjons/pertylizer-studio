//! Live notes played on top of the loop.
use super::*;

impl PatternLoopPlayback {
    /// Trigger a live monitored key press independently of sequenced pattern gates. A key of
    /// the user interface has no channel.
    /// Never fails playback or erases captured input if voice admission or key range refuses.
    pub fn monitor_note_on(
        &mut self,
        channel: Option<MidiChannel>,
        key: MidiNote,
        velocity: NoteVelocity,
    ) -> MonitorDispatchOutcome {
        let mapped = match self.monitored_key(key) {
            Ok(mapped) => mapped,
            Err(diag) => {
                return MonitorDispatchOutcome::Refused(monitor_refusal_from_diag(diag));
            }
        };
        let Some(vel_byte) = MidiVelocityByte::from_note_velocity(velocity) else {
            return MonitorDispatchOutcome::Refused(MonitorRefusalReason::SilentVelocity);
        };
        match self.press_monitored(self.stream.clock(), (channel, mapped), vel_byte) {
            Ok(QueueOutcome::Queued(_)) => MonitorDispatchOutcome::Queued,
            Ok(QueueOutcome::Capacity) => {
                MonitorDispatchOutcome::Refused(MonitorRefusalReason::StreamCapacity)
            }
            Err(error) => MonitorDispatchOutcome::Refused(MonitorRefusalReason::EngineError(
                error.to_string(),
            )),
        }
    }

    /// Presses a mapped key, which is held from then on if the stream has room for it.
    pub(super) fn press_monitored(
        &mut self,
        at: SampleTime,
        (channel, key): MonitoredKey,
        velocity: MidiVelocityByte,
    ) -> Result<QueueOutcome, JobError> {
        let bytes = note_on(channel.unwrap_or(MidiChannel::CH1), key, velocity);
        let queued = self.try_queue_monitor(at, channel, bytes, key)?;
        if matches!(queued, QueueOutcome::Queued(_)) {
            let held = self.active_monitor.entry((channel, key)).or_default();
            held.push(velocity);
        }
        Ok(queued)
    }

    /// Release a live monitored key press independently of sequenced pattern gates.
    pub fn monitor_note_off(
        &mut self,
        channel: Option<MidiChannel>,
        key: MidiNote,
    ) -> MonitorDispatchOutcome {
        let held = match self.monitored_key(key) {
            Ok(mapped) => (channel, mapped),
            Err(diag) => {
                return MonitorDispatchOutcome::Refused(monitor_refusal_from_diag(diag));
            }
        };
        if !self.active_monitor.contains_key(&held) {
            return MonitorDispatchOutcome::Refused(MonitorRefusalReason::UnmatchedRelease);
        }
        let outcome = match self.try_queue_monitor_release(self.stream.clock(), held) {
            Ok(QueueOutcome::Queued(_)) => MonitorDispatchOutcome::Queued,
            Ok(QueueOutcome::Capacity) => {
                self.pending_monitor_releases.push(held);
                MonitorDispatchOutcome::Refused(MonitorRefusalReason::StreamCapacity)
            }
            Err(error) => {
                return MonitorDispatchOutcome::Refused(MonitorRefusalReason::EngineError(
                    error.to_string(),
                ));
            }
        };
        if let Some(pressed) = self.active_monitor.get_mut(&held) {
            pressed.pop();
            if pressed.is_empty() {
                self.active_monitor.remove(&held);
            }
        }
        outcome
    }

    fn monitored_key(&self, key: MidiNote) -> Result<MidiNote, PatternPlaybackDiagnostic> {
        mapped_key_for_note(
            key,
            self.range,
            self.transpose,
            &self.tuning,
            self.clock.rate(),
            None,
        )
    }

    /// Release all currently held live monitored keys without affecting sequenced loop playback.
    pub fn monitor_panic(&mut self) -> Result<(), JobError> {
        self.queue_all_monitored_releases(self.stream.clock())
    }

    /// Sends a controller to the MIDI keys. Returns whether the loop took it.
    pub fn monitor_expression(&mut self, expression: MidiExpression) -> Result<bool, JobError> {
        let mut target = MidiNote::MIN;
        let Some(bytes) = expression.mapped(|key| {
            target = self.monitored_key(key).ok()?;
            Some(target)
        }) else {
            return Ok(false);
        };
        let at = self.stream.clock();
        let queued = self.try_queue_monitor(at, Some(expression.channel()), bytes, target)?;
        Ok(matches!(queued, QueueOutcome::Queued(_)))
    }

    pub(super) fn try_queue_monitor(
        &mut self,
        at: SampleTime,
        channel: Option<MidiChannel>,
        bytes: [u8; 3],
        key: MidiNote,
    ) -> Result<QueueOutcome, JobError> {
        let next = self.monitor_serial.next()?;
        let source = if channel.is_some() {
            self.midi_source
        } else {
            self.monitor_source
        };
        let id = AuditionId::new(source, next.as_u64()).map_err(rendering)?;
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

    pub(super) fn try_queue_monitor_release(
        &mut self,
        at: SampleTime,
        (channel, key): MonitoredKey,
    ) -> Result<QueueOutcome, JobError> {
        let bytes = note_off(channel.unwrap_or(MidiChannel::CH1), key);
        self.try_queue_monitor(at, channel, bytes, key)
    }

    pub(super) fn queue_all_monitored_releases(&mut self, at: SampleTime) -> Result<(), JobError> {
        let active = std::mem::take(&mut self.active_monitor);
        for (key, pressed) in active {
            let releases = std::iter::repeat_n(key, pressed.len());
            self.pending_monitor_releases.extend(releases);
        }
        self.flush_pending_releases(at)
    }
}
