//! Pair physical releases with the gesture that accepted the press.
use super::*;
use perty_core::midi::MidiChannel;
use perty_engine::midi_input::Midi1Event;
use perty_project::{document::MidiChannelSelection, notes::NoteVelocity, sampling::UnitValue};
use perty_render::owned_patch::jobs::MidiVelocityByte;

struct Down {
    latched: bool,
    channel: MidiChannel,
    key: MidiNote,
    target: std::sync::Weak<Press>,
}

#[derive(Default)]
pub(super) struct Held(Vec<Down>, BTreeSet<MidiChannel>);
impl Held {
    pub(super) fn clear(&mut self) {
        self.1.clear();
        while !self.0.is_empty() {
            self.release(0);
        }
    }

    pub(super) fn mode(&mut self, channel: MidiChannel, mode: Mode) {
        mode.apply(channel, &mut self.1);
        let mut i = 0;
        while let Some(d) = self.0.get_mut(i) {
            if d.channel == channel && mode.release(&mut d.latched, self.1.contains(&channel)) {
                self.release(i);
            } else {
                i += 1;
            }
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
        if let Source::Key(_, _, Some(_)) = &press.source {
            let mut others = self
                .0
                .iter()
                .filter(|d| d.target.ptr_eq(&down.target))
                .peekable();
            if others.peek().is_none() {
                press.release.store(true, Ordering::Release);
            } else if !others.any(|d| d.key == down.key) {
                press.keys.push(|| sequence::Input {
                    lane: None,
                    key: down.key,
                    velocity: None,
                    at: None,
                });
            }
        }
    }

    pub(super) fn play(
        &mut self,
        session: &Session,
        input: Midi1Input,
        pedal: bool,
    ) -> Result<Option<String>, RuntimeError> {
        let player = &session.audition;
        let channel = input.channel();
        let (key, velocity) = match input.event() {
            Midi1Event::KeyRelease { key, .. } => {
                if let Some(i) = self
                    .0
                    .iter()
                    .position(|d| !d.latched && d.key == key && d.channel == channel)
                {
                    if pedal && self.0[i].target.strong_count() > 0 {
                        self.0[i].latched = true;
                    } else {
                        self.release(i);
                    }
                }
                return Ok(Some(format!(
                    "{} up",
                    super::super::super::keyboard::note_name(key)
                )));
            }
            Midi1Event::NoteOn { key, velocity } => (key, velocity),
            _ => return Ok(Some("Unsupported controller".into())),
        };
        while let Some(i) = self
            .0
            .iter()
            .position(|d| d.latched && d.key == key && d.channel == channel)
        {
            self.release(i);
        }
        let current =
            player.state.current.borrow().clone().filter(|p| {
                !p.released() && !p.stopped() && !matches!(p.source, Source::MapKey(..))
            });
        let target = match current.as_deref().map(|p| &p.source) {
            Some(Source::Pattern(..)) => return Ok(Some("Loop changed".into())),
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
            latched: false,
            channel,
            key,
            target: Default::default(),
        });
        if !player.audio().get()? && !player.taking() {
            return Ok(Some("Audio output off".into()));
        }
        let Ok(value) = UnitValue::try_from(velocity.as_f32()) else {
            return Ok(Some("Invalid velocity".into()));
        };
        let velocity = NoteVelocity::new(value);
        let reason = player.refusal(id, key);
        if let Some(press) = current.as_ref() {
            match &press.source {
                Source::Key(active, _, Some(_)) if *active == id => {
                    if let Some(reason) = reason {
                        return Ok(Some(reason));
                    }
                    press.keys.push(|| sequence::Input {
                        lane: None,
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
