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
        self.monitor_channel_on(None, key, velocity)
    }
    pub fn monitor_channel_on(
        &mut self,
        channel: Option<MidiChannel>,
        key: MidiNote,
        velocity: NoteVelocity,
    ) -> MonitorDispatchOutcome {
        let rate = self.clock.rate();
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
        match self.try_queue_monitor(
            at,
            channel,
            [
                0x90 | (channel.unwrap_or(MidiChannel::CH1).as_u8() - 1),
                mapped.as_u8(),
                vel_byte.as_u8(),
            ],
            mapped,
        ) {
            Ok(QueueOutcome::Queued(_)) => {
                *self.active_monitor.entry((channel, mapped)).or_insert(0) += 1;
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
        self.monitor_channel_off(None, key)
    }
    pub fn monitor_channel_off(
        &mut self,
        channel: Option<MidiChannel>,
        key: MidiNote,
    ) -> MonitorDispatchOutcome {
        let rate = self.clock.rate();
        let mapped =
            match mapped_key_for_note(key, self.range, self.transpose, &self.tuning, rate, None) {
                Ok(mapped) => mapped,
                Err(diag) => {
                    return MonitorDispatchOutcome::Refused(monitor_refusal_from_diag(diag));
                }
            };
        if !self.active_monitor.contains_key(&(channel, mapped)) {
            return MonitorDispatchOutcome::Refused(MonitorRefusalReason::UnmatchedRelease);
        }
        let at = self.stream.clock();
        match self.try_queue_monitor(
            at,
            channel,
            [
                0x80 | (channel.unwrap_or(MidiChannel::CH1).as_u8() - 1),
                mapped.as_u8(),
                0,
            ],
            mapped,
        ) {
            Ok(QueueOutcome::Queued(_)) => {
                if let Some(count) = self.active_monitor.get_mut(&(channel, mapped)) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        self.active_monitor.remove(&(channel, mapped));
                    }
                }
                MonitorDispatchOutcome::Queued
            }
            Ok(QueueOutcome::Capacity) => {
                if let Some(count) = self.active_monitor.get_mut(&(channel, mapped))
                    && *count > 0
                {
                    *count -= 1;
                    if *count == 0 {
                        self.active_monitor.remove(&(channel, mapped));
                    }
                    self.pending_monitor_releases.push((channel, mapped));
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

    pub fn monitor_expression(
        &mut self,
        expression: super::super::MidiExpression,
    ) -> Result<bool, JobError> {
        let mut target = None;
        let Some(bytes) = expression.mapped(|key| {
            let mapped = mapped_key_for_note(
                key,
                self.range,
                self.transpose,
                &self.tuning,
                self.clock.rate(),
                None,
            )
            .ok()?;
            target = Some(mapped);
            Some(mapped)
        }) else {
            return Ok(false);
        };
        let channel = expression.channel();
        Ok(matches!(
            self.try_queue_monitor(
                self.stream.clock(),
                Some(channel),
                bytes,
                target.unwrap_or(MidiNote::MIN)
            )?,
            QueueOutcome::Queued(_)
        ))
    }

    pub(super) fn try_queue_monitor(
        &mut self,
        at: SampleTime,
        channel: Option<MidiChannel>,
        bytes: [u8; 3],
        key: MidiNote,
    ) -> Result<QueueOutcome, JobError> {
        let next = self.monitor_serial.next()?;
        let id = AuditionId::new(
            if channel.is_some() {
                self.midi_source
            } else {
                self.monitor_source
            },
            next.as_u64(),
        )
        .map_err(rendering)?;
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
