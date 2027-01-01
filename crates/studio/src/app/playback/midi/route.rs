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
pub(super) struct Held {
    down: Vec<Down>,
    pedals: BTreeSet<MidiChannel>,
    preview: std::sync::Weak<Press>,
    filter: Option<MidiChannelSelection>,
}
impl Held {
    pub(super) fn clear(&mut self) {
        self.pedals.clear();
        self.filter = None;
        if let Some(press) = std::mem::take(&mut self.preview).upgrade() {
            press.keys.retire();
        }
        while !self.down.is_empty() {
            self.release(0);
        }
    }

    pub(super) fn expression(&mut self, message: MidiExpression) -> bool {
        if let Some(p) = self.preview.upgrade()
            && !p.stopped()
        {
            if message == MidiExpression::reset(message.channel()) {
                p.keys.retire();
            } else if matches!(self.filter,Some(MidiChannelSelection::Channel(ch)) if ch!=message.channel())
            {
                return true;
            }
            if !p.released() {
                return p.keys.expression(message);
            }
        }
        true
    }

    pub(super) fn mode(&mut self, channel: MidiChannel, mode: Mode) {
        if let Some(p) = self.preview.upgrade() {
            p.keys.barrier();
        }
        mode.apply(channel, &mut self.pedals);
        let mut i = 0;
        while let Some(d) = self.down.get_mut(i) {
            if d.channel == channel && mode.release(&mut d.latched, self.pedals.contains(&channel))
            {
                self.release(i);
            } else {
                i += 1;
            }
        }
    }
    fn release(&mut self, index: usize) {
        let down = self.down.remove(index);
        let Some(press) = down.target.upgrade() else {
            return;
        };
        if press.stopped() || press.released() {
            return;
        }
        if let Source::Key(_, _, Some(_)) = &press.source {
            let mut others = self
                .down
                .iter()
                .filter(|d| d.target.ptr_eq(&down.target))
                .peekable();
            if others.peek().is_none() {
                press.release.store(true, Ordering::Release);
            } else if !others.any(|d| d.key == down.key && d.channel == down.channel) {
                press.keys.push(|| sequence::Input {
                    lane: Some(sequence::MidiSlot::preview(down.channel)),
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
        controls: &[MidiExpression],
    ) -> Result<Option<String>, RuntimeError> {
        let player = &session.audition;
        let channel = input.channel();
        let (key, velocity) = match input.event() {
            Midi1Event::KeyRelease { key, .. } => {
                if let Some(i) = self
                    .down
                    .iter()
                    .position(|d| !d.latched && d.key == key && d.channel == channel)
                {
                    if pedal && self.down[i].target.strong_count() > 0 {
                        self.down[i].latched = true;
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
            .down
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
        if self.down.len() >= 128 {
            return Ok(None);
        }
        self.down.push(Down {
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
                        lane: Some(sequence::MidiSlot::preview(channel)),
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
            if !player.start(Source::Key(id, key, Some((channel, byte))))? {
                return Ok(Some("Preview busy".into()));
            }
        }
        if let Some(down) = self.down.last_mut()
            && let Some(press) = player.state.current.borrow().as_ref()
        {
            down.target = Arc::downgrade(press);
            self.preview = down.target.clone();
            self.filter = Some(instrument.performance.midi_channel);
            if current.is_none() {
                for &message in controls {
                    let ch = message.channel();
                    if matches!(instrument.performance.midi_channel,MidiChannelSelection::Channel(c) if c!=ch)
                    {
                        continue;
                    }
                    if !press.keys.expression(message) {
                        return Ok(None);
                    }
                }
            }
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
