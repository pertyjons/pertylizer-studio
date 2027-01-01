//! Pair physical releases with the gesture that accepted the press.
use super::*;
use crate::app::keyboard::note_name;
use perty_render::owned_patch::jobs::MidiVelocityByte;
use sequence::{Input, MidiSlot};

/// More keys than this would hide a lost release.
const KEYS: usize = 128;

#[derive(Default)]
pub(super) struct Held {
    /// A refused key has no target. It is kept, so that its release ends no other press.
    down: Holds<Weak<Press>>,
    pedals: BTreeSet<MidiChannel>,
    preview: Option<Target>,
}
impl Held {
    pub(super) fn clear(&mut self) {
        self.pedals.clear();
        if let Some((press, _)) = self.preview.take()
            && let Some(press) = press.upgrade()
        {
            press.keys.retire();
        }
        while !self.down.0.is_empty() {
            let held = self.down.0.remove(0);
            self.release(&held);
        }
    }

    /// Returns false when the preview has no room for the message.
    pub(super) fn expression(&mut self, message: MidiExpression) -> bool {
        let Some((press, selection)) = &self.preview else {
            return true;
        };
        let Some(press) = press.upgrade().filter(|press| !press.stopped()) else {
            return true;
        };
        if message.is_reset() {
            press.keys.retire();
        } else if !selection.accepts(message.channel()) {
            return true;
        }
        press.released() || press.keys.expression(message)
    }

    pub(super) fn mode(&mut self, channel: MidiChannel, mode: Mode) {
        if let Some((press, _)) = &self.preview
            && let Some(press) = press.upgrade()
        {
            press.keys.barrier();
        }
        mode.apply(channel, &mut self.pedals);
        let pedal = self.pedals.contains(&channel);
        while let Some(held) = self.down.take_ended(channel, mode, pedal) {
            self.release(&held);
        }
    }

    /// Ends a key that has been taken out. The preview ends with its last key.
    fn release(&self, held: &Hold<Weak<Press>>) {
        let Some(press) = held.target.upgrade() else {
            return;
        };
        if press.stopped() || press.released() {
            return;
        }
        let mut others = self
            .down
            .0
            .iter()
            .filter(|other| other.target.ptr_eq(&held.target))
            .peekable();
        if others.peek().is_none() {
            press.release.store(true, Ordering::Release);
        } else if !others.any(|other| other.key == held.key && other.channel == held.channel) {
            push(&press, held.channel, held.key, None);
        }
    }

    /// Plays an edge through a preview, and says what it did. Returns none when the input
    /// must be reset.
    pub(super) fn play(
        &mut self,
        session: &Session,
        edge: KeyEdge,
        pedal: bool,
        controls: &[MidiExpression],
    ) -> Result<Option<String>, RuntimeError> {
        let KeyEdge {
            channel,
            key,
            velocity,
        } = edge;
        let Some(velocity) = velocity else {
            if let Some(index) = self.down.pressed(channel, key) {
                let held = &mut self.down.0[index];
                if pedal && held.target.strong_count() > 0 {
                    held.latched = true;
                } else {
                    let held = self.down.0.remove(index);
                    self.release(&held);
                }
            }
            return Ok(Some(format!("{} up", note_name(key))));
        };
        while let Some(held) = self.down.take_latched(channel, key) {
            self.release(&held);
        }
        let player = &session.audition;
        let current =
            player.state.current.borrow().clone().filter(|p| {
                !p.released() && !p.stopped() && !matches!(p.source, Source::MapKey(..))
            });
        // The instrument of the preview that the key can join.
        let joined = match current.as_deref().map(|p| &p.source) {
            Some(Source::Pattern(..)) => return Ok(Some("Loop changed".into())),
            Some(Source::Arrangement { .. }) => return Ok(Some("Arrangement playing".into())),
            Some(Source::Key(active, _, Some(_))) => Some(*active),
            Some(_) => return Ok(Some("Another preview is active".into())),
            None => None,
        };
        let Some(id) = session.instruments.target().get()? else {
            return Ok(Some("Select an instrument".into()));
        };
        let snapshot = player.state.snapshot.borrow().clone();
        let instruments = &snapshot.document().data().instruments;
        let Some(instrument) = instruments.iter().find(|i| i.id == id) else {
            return Ok(Some("Instrument unavailable".into()));
        };
        let selection = instrument.performance.midi_channel;
        if !selection.accepts(channel) {
            return Ok(Some("Channel filtered".into()));
        }
        if self.down.0.len() >= KEYS {
            return Ok(None);
        }
        self.down.0.push(Hold {
            channel,
            key,
            latched: false,
            target: Weak::new(),
        });
        if !player.audio().get()? && !player.taking() {
            return Ok(Some("Audio output off".into()));
        }
        if joined.is_some_and(|active| active != id) {
            return Ok(Some("Release the previous instrument".into()));
        }
        if let Some(reason) = player.refusal(id, key) {
            return Ok(Some(reason));
        }
        let starts = current.is_none();
        let press = if let Some(press) = current {
            push(&press, channel, key, Some(velocity));
            Some(press)
        } else {
            let Some(byte) = MidiVelocityByte::from_note_velocity(velocity) else {
                return Ok(Some("Silent velocity".into()));
            };
            if !player.start(Source::Key(id, key, Some((channel, byte))))? {
                return Ok(Some("Preview busy".into()));
            }
            player.state.current.borrow().clone()
        };
        if let Some(press) = press
            && let Some(held) = self.down.0.last_mut()
        {
            held.target = Arc::downgrade(&press);
            self.preview = Some((held.target.clone(), selection));
            if starts {
                for &message in controls {
                    if selection.accepts(message.channel()) && !press.keys.expression(message) {
                        return Ok(None);
                    }
                }
            }
        }
        Ok(Some(format!(
            "{} · Instrument {}",
            note_name(key),
            id.as_u64()
        )))
    }
}

fn push(press: &Press, channel: MidiChannel, key: MidiNote, velocity: Option<NoteVelocity>) {
    press.keys.push(|| Input {
        midi: Some(MidiSlot::preview(channel)),
        key,
        velocity,
        at: None,
    });
}

#[cfg(test)]
mod tests;
