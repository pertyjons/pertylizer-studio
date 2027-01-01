//! A new program for a loop that plays.
use super::*;
use std::mem::swap;

impl PatternLoopPlayback {
    /// Goes on in a program of `after`, from the same place in the loop. Effects keep their
    /// state. Notes that are held start again. An error leaves the loop as it was.
    pub(super) fn rebuild(&mut self, after: &ProjectSnapshot) -> Result<(), JobError> {
        let mut next =
            Self::prepare_pattern(after, self.pattern, self.instrument, self.clock.rate())?;
        for (&(channel, key), pressed) in &self.active_monitor {
            for &velocity in pressed {
                let bytes = note_on(channel.unwrap_or(MidiChannel::CH1), key, velocity);
                let queued = next.try_queue_monitor(SampleTime::ZERO, channel, bytes, key)?;
                if matches!(queued, QueueOutcome::Queued(_)) {
                    let held = next.active_monitor.entry((channel, key)).or_default();
                    held.push(velocity);
                }
            }
        }
        next.handover = Some(Handover::between(&mut self.stream, &mut next.stream)?);
        next.chase_after_seek = self.playing || self.chase_after_seek;
        // Everything that is not the program or its notes goes on.
        next.playing = self.playing;
        next.version = self.version;
        next.pass_varying = self.pass_varying;
        next.prepared_pass = self.prepared_pass;
        next.next_recording_source_gen = self.next_recording_source_gen;
        swap(&mut next.clock, &mut self.clock);
        swap(&mut next.snapshot, &mut self.snapshot);
        swap(&mut next.overlays, &mut self.overlays);
        swap(&mut next.intervals, &mut self.intervals);
        swap(&mut next.edges, &mut self.edges);
        swap(&mut next.diagnostics, &mut self.diagnostics);
        swap(&mut next.active_recording, &mut self.active_recording);
        swap(&mut next.sealed_recording, &mut self.sealed_recording);
        *self = next;
        Ok(())
    }
}
