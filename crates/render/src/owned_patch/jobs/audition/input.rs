//! Keys, sequence edges and releases.
use super::*;

impl Audition {
    fn queue(&mut self, bytes: [u8; 3]) -> Result<AuditionId, JobError> {
        let serial = self
            .last
            .map_or(0, AuditionId::serial)
            .checked_add(1)
            .ok_or(JobError::Limit("preview event identity"))?;
        let id = AuditionId::new(self.source, serial).map_err(rendering)?;
        self.stream
            .queue(
                id,
                self.stream.clock(),
                Midi1Input::from_bytes(bytes).map_err(rendering)?,
            )
            .map_err(rendering)?;
        self.last = Some(id);
        Ok(id)
    }

    /// Reuse a released instrument without cutting tails or retargeting a held key.
    pub fn press_key(&mut self, key: MidiNote) -> Result<(), JobError> {
        if !self.released() {
            return Err(rendering("Previous preview key is still active"));
        }
        let mapped = mapped_key(key, self.range, self.transpose)?;
        check_pitch(&self.tuning, mapped, self.rate)?;
        self.key = mapped;
        self.press()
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
            // MIDI 1 reserves zero for note-off. Silent notes are skipped by the sequencer.
            let value = v.as_unit().as_normalized().as_f32();
            if value == 0. {
                return Err(rendering("Skip silent gates before sequencing"));
            }
            [0x90, mapped.as_u8(), (value * 127.).round().max(1.) as u8]
        } else {
            [0x80, mapped.as_u8(), 0]
        };
        let id = self.queue(bytes)?;
        self.edges.push(Some(id));
        Ok(())
    }

    pub fn press(&mut self) -> Result<(), JobError> {
        if !self.released() {
            return Err(rendering("Previous preview key is still active"));
        }
        self.onset = Some(self.queue([0x90, self.key.as_u8(), 127])?);
        self.held = true;
        Ok(())
    }

    pub fn release(&mut self) -> Result<(), JobError> {
        if !self.held {
            return Err(rendering("No preview key held"));
        }
        self.release = Some(self.queue([0x80, self.key.as_u8(), 0])?);
        self.held = false;
        Ok(())
    }

    pub(super) fn cancel_pending(&mut self) -> Result<(), JobError> {
        self.stream.interrupt();
        // render drains resolved edges synchronously. Only cancellations should remain.
        let mut complete = true;
        for id in [self.onset.take(), self.release.take()]
            .into_iter()
            .chain(self.edges.drain(..))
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
            && self.stream.holds() == EventCount::NONE
    }
}
