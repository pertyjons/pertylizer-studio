//! Keys, sequence edges and releases.
use super::super::{
    MidiExpression,
    expression::{note_off, note_on},
};
use super::*;
use perty_project::document::PerformanceSettings;

/// Keys held beside the first one.
const CHORD_KEYS: usize = 15;
/// Chord edges in one block. Later ones wait for the next block. The stream has
/// 32 slots for held notes and queued events, and one edge can take several.
const CHORD_EDGES: usize = 8;
/// Waiting edges after which new keys are refused. Releases always fit.
const CHORD_BACKLOG: usize = 64;

impl Audition {
    fn queue(&mut self, bytes: [u8; 3]) -> Result<AuditionId, JobError> {
        self.offer(bytes)?
            .ok_or(JobError::Limit("preview event queue"))
    }

    /// Queues one event, or returns `None` when the stream has no room yet.
    fn offer(&mut self, bytes: [u8; 3]) -> Result<Option<AuditionId>, JobError> {
        let serial = self
            .last
            .map_or(0, AuditionId::serial)
            .checked_add(1)
            .ok_or(JobError::Limit("preview event identity"))?;
        let id = AuditionId::new(self.source, serial).map_err(rendering)?;
        match self.stream.queue(
            id,
            self.stream.clock(),
            Midi1Input::from_bytes(bytes).map_err(rendering)?,
        ) {
            Ok(()) => {
                self.last = Some(id);
                Ok(Some(id))
            }
            Err(LiveInputError::Capacity) => Ok(None),
            Err(error) => Err(rendering(error)),
        }
    }

    /// Moves waiting chord edges into the stream, as many as fit.
    pub(super) fn offer_waiting(&mut self) -> Result<(), JobError> {
        // Leave room for the first key, whose edges cannot wait.
        while self.extras.len() < CHORD_EDGES
            && let Some(&bytes) = self.waiting.front()
        {
            let Some(id) = self.offer(bytes)? else {
                break;
            };
            self.waiting.pop_front();
            self.extras.push(Some(id));
        }
        Ok(())
    }

    /// Whether the instrument has this key, without preparing a preview.
    pub fn accepts(performance: &PerformanceSettings, key: MidiNote) -> Result<(), JobError> {
        Self::effective_key(performance, key).map(|_| ())
    }

    /// Key presented to the patch after performance range and transposition.
    pub fn effective_key(
        performance: &PerformanceSettings,
        key: MidiNote,
    ) -> Result<MidiNote, JobError> {
        mapped_key(
            key,
            performance.key_range,
            performance.transpose.as_semitones(),
        )
    }

    /// Holds another key beside the first one. An error refuses only this key.
    /// Holding a key that is held already has no effect.
    pub fn add_key(
        &mut self,
        channel: MidiChannel,
        key: MidiNote,
        velocity: MidiVelocityByte,
    ) -> Result<(), JobError> {
        let mapped = mapped_key(key, self.range, self.transpose)?;
        check_pitch(&self.tuning, mapped, self.rate)?;
        if (self.held && channel == self.channel && mapped == self.key)
            || self.chord_key(channel, mapped).is_some()
        {
            return Ok(());
        }
        // More held keys than the stream has cells for would block its releases.
        if self.chord.len() >= CHORD_KEYS {
            return Err(JobError::Limit("keys held at once"));
        }
        if self.waiting.len() >= CHORD_BACKLOG {
            return Err(JobError::Limit("keys waiting to sound"));
        }
        self.chorded = true;
        self.chord.push((channel, mapped, velocity));
        self.waiting.push_back(note_on(channel, mapped, velocity));
        Ok(())
    }

    /// Releases one key of a chord. Releasing a key that is not held, such as
    /// one that was refused, has no effect.
    pub fn drop_key(&mut self, channel: MidiChannel, key: MidiNote) -> Result<(), JobError> {
        let Ok(mapped) = mapped_key(key, self.range, self.transpose) else {
            return Ok(());
        };
        if self.held && channel == self.channel && mapped == self.key {
            return self.release();
        }
        if let Some(held) = self.chord_key(channel, mapped) {
            let _press = self.chord.remove(held);
            self.waiting.push_back(note_off(channel, mapped));
        }
        Ok(())
    }

    fn chord_key(&self, channel: MidiChannel, key: MidiNote) -> Option<usize> {
        let mut chord = self.chord.iter();
        chord.position(|&(on, held, _)| (on, held) == (channel, key))
    }

    /// Releases every key that is still held.
    pub fn release_keys(&mut self) -> Result<(), JobError> {
        for (channel, key, _) in std::mem::take(&mut self.chord) {
            self.waiting.push_back(note_off(channel, key));
        }
        if self.held { self.release() } else { Ok(()) }
    }

    /// Reuse a released instrument without cutting tails or retargeting a held key.
    pub fn press_key(
        &mut self,
        channel: MidiChannel,
        key: MidiNote,
        velocity: MidiVelocityByte,
    ) -> Result<(), JobError> {
        if !self.released() {
            return Err(rendering("Previous preview key is still active"));
        }
        let mapped = mapped_key(key, self.range, self.transpose)?;
        check_pitch(&self.tuning, mapped, self.rate)?;
        self.key = mapped;
        self.press_at(channel, velocity)
    }

    /// Cold sequencer producer. A missing velocity releases the key.
    /// The caller owns the gates and must not mix them with manual key presses.
    pub fn sequence_edge(
        &mut self,
        key: MidiNote,
        velocity: Option<perty_project::notes::NoteVelocity>,
    ) -> Result<(), JobError> {
        if self.held || self.onset.is_some() || self.release.is_some() {
            return Err(rendering("Manual preview key active"));
        }
        let mapped = mapped_key(key, self.range, self.transpose)?;
        check_pitch(&self.tuning, mapped, self.rate)?;
        let bytes = if let Some(v) = velocity {
            let velocity = MidiVelocityByte::from_note_velocity(v)
                .ok_or_else(|| rendering("Skip silent gates before sequencing"))?;
            note_on(MidiChannel::CH1, mapped, velocity)
        } else {
            note_off(MidiChannel::CH1, mapped)
        };
        let id = self.queue(bytes)?;
        self.edges.push(Some(id));
        Ok(())
    }

    pub fn press(&mut self) -> Result<(), JobError> {
        self.press_at(MidiChannel::CH1, MidiVelocityByte::MAX)
    }

    /// Start a manual audition with the same MIDI velocity as a pattern note.
    pub fn press_at(
        &mut self,
        channel: MidiChannel,
        velocity: MidiVelocityByte,
    ) -> Result<(), JobError> {
        if !self.released() {
            return Err(rendering("Previous preview key is still active"));
        }
        self.channel = channel;
        self.velocity = velocity;
        self.onset = Some(self.queue(note_on(channel, self.key, velocity))?);
        self.held = true;
        self.chorded = false;
        Ok(())
    }

    /// Queues a controller, in order with the keys of the chord.
    pub fn expression(&mut self, expression: MidiExpression) -> Result<(), JobError> {
        if self.waiting.len() >= CHORD_BACKLOG {
            return Err(JobError::Limit("preview expression queue"));
        }
        if let Some(bytes) =
            expression.mapped(|key| mapped_key(key, self.range, self.transpose).ok())
        {
            self.waiting.push_back(bytes);
            self.controllers.take(expression);
        }
        Ok(())
    }

    pub fn release(&mut self) -> Result<(), JobError> {
        if !self.held {
            return Err(rendering("No preview key held"));
        }
        self.release = Some(self.queue(note_off(self.channel, self.key))?);
        self.held = false;
        Ok(())
    }

    pub(super) fn cancel_pending(&mut self) -> Result<(), JobError> {
        self.stream.interrupt();
        self.waiting.clear();
        self.chord.clear();
        // render drains resolved edges synchronously. Only cancellations should remain.
        let mut complete = true;
        for id in [self.onset.take(), self.release.take()]
            .into_iter()
            .chain(self.edges.drain(..))
            .chain(self.extras.drain(..))
            .flatten()
        {
            complete &= matches!(
                self.stream.take_outcome(id),
                Some(AuditionOutcome::Cancelled)
            );
        }
        if !complete {
            return Err(preparation(
                "Missing or unexpected preview cancellation receipt",
            ));
        }
        Ok(())
    }

    pub fn released(&self) -> bool {
        !self.held
            && self.onset.is_none()
            && self.release.is_none()
            && self.edges.is_empty()
            && self.chord.is_empty()
            && self.waiting.is_empty()
            && self.extras.is_empty()
            && self.stream.holds() == EventCount::NONE
    }
}
