//! Pair physical releases with the gesture that accepted the press.
use super::*;
use perty_core::midi::MidiChannel;
use perty_engine::midi_input::Midi1Event;
use perty_project::{document::MidiChannelSelection, notes::NoteVelocity, sampling::UnitValue};
use perty_render::owned_patch::jobs::MidiVelocityByte;

struct Down {
    channel: MidiChannel,
    key: MidiNote,
    target: std::sync::Weak<Press>,
}

#[derive(Default)]
pub(super) struct Held(Vec<Down>);
impl Held {
    pub(super) fn clear(&mut self) {
        while !self.0.is_empty() {
            self.release(0);
        }
    }

    fn release(&mut self, index: usize) {
        let down = self.0.remove(index);
        let Some(press) = down.target.upgrade() else {
            return;
        };
        if press.stopped() || press.released() {
            return;
        }
        match &press.source {
            Source::Pattern(_, _, sequence) => {
                sequence.monitor(down.key, None, press.output.as_deref())
            }
            Source::Key(_, _, Some(_)) => {
                let mut others = self
                    .0
                    .iter()
                    .filter(|d| d.target.ptr_eq(&down.target))
                    .peekable();
                if others.peek().is_none() {
                    press.release.store(true, Ordering::Release);
                } else if !others.any(|d| d.key == down.key) {
                    press.keys.push(|| sequence::Input {
                        key: down.key,
                        velocity: None,
                        at: None,
                    });
                }
            }
            _ => {}
        }
    }

    pub(super) fn play(
        &mut self,
        session: &Session,
        input: Midi1Input,
    ) -> Result<Option<String>, RuntimeError> {
        let player = &session.audition;
        let channel = input.channel();
        let (key, velocity) = match input.event() {
            Midi1Event::KeyRelease { key, .. } => {
                if let Some(i) = self
                    .0
                    .iter()
                    .position(|d| d.key == key && d.channel == channel)
                {
                    self.release(i);
                }
                return Ok(Some(format!(
                    "{} up",
                    super::super::super::keyboard::note_name(key)
                )));
            }
            Midi1Event::NoteOn { key, velocity } => (key, velocity),
            _ => return Ok(Some("Unsupported controller".into())),
        };
        let current =
            player.state.current.borrow().clone().filter(|p| {
                !p.released() && !p.stopped() && !matches!(p.source, Source::MapKey(..))
            });
        let target = match current.as_deref().map(|p| &p.source) {
            Some(Source::Pattern(id, ..)) => Some(*id),
            Some(Source::Arrangement { .. }) => return Ok(Some("Arrangement playing".into())),
            Some(Source::Key(_, _, Some(_))) | None => session.instruments.target().get()?,
            _ => return Ok(Some("Another preview is active".into())),
        };
        let Some(id) = target else {
            return Ok(Some("Select an instrument".into()));
        };
        let snapshot = player.state.snapshot.borrow().clone();
        let Some(instrument) = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == id)
        else {
            return Ok(Some("Instrument unavailable".into()));
        };
        if matches!(instrument.performance.midi_channel,MidiChannelSelection::Channel(c) if c!=channel)
        {
            return Ok(Some("Channel filtered".into()));
        }
        if self.0.len() >= 128 {
            return Ok(None);
        }
        self.0.push(Down {
            key,
            channel,
            target: Default::default(),
        });
        if !player.audio().get()? {
            return Ok(Some("Audio output off".into()));
        }
        let Ok(value) = UnitValue::try_from(velocity.as_f32()) else {
            return Ok(Some("Invalid velocity".into()));
        };
        let velocity = NoteVelocity::new(value);
        let reason = player.refusal(id, key);
        if let Some(press) = current.as_ref() {
            match &press.source {
                Source::Pattern(_, _, sequence) => {
                    if player.taking() {
                        return Ok(Some("MIDI recording unavailable".into()));
                    }
                    sequence.monitor(key, Some(velocity), press.output.as_deref());
                }
                Source::Key(active, _, Some(_)) if *active == id => {
                    if let Some(reason) = reason {
                        return Ok(Some(reason));
                    }
                    press.keys.push(|| sequence::Input {
                        key,
                        velocity: Some(velocity),
                        at: None,
                    });
                }
                _ => return Ok(Some("Release the previous instrument".into())),
            }
        } else {
            if let Some(reason) = reason {
                return Ok(Some(reason));
            }
            let Some(byte) = MidiVelocityByte::from_note_velocity(velocity) else {
                return Ok(Some("Silent velocity".into()));
            };
            if !player.start(Source::Key(id, key, Some(byte)))? {
                return Ok(Some("Preview busy".into()));
            }
        }
        if let Some(down) = self.0.last_mut()
            && let Some(press) = player.state.current.borrow().as_ref()
        {
            down.target = Arc::downgrade(press);
        }
        Ok(Some(reason.unwrap_or_else(|| {
            format!(
                "{} · Instrument {}",
                super::super::super::keyboard::note_name(key),
                id.as_u64()
            )
        })))
    }
}

#[cfg(test)]
mod tests;
