//! The MIDI messages that a preview or a loop sends to its live stream.
use super::MidiVelocityByte;
use perty_core::midi::{MidiChannel, MidiNote};
use perty_engine::midi_input::{Midi1Event, Midi1Input};

/// A status byte for `channel`.
const fn status(kind: u8, channel: MidiChannel) -> u8 {
    kind | (channel.as_u8() - 1)
}

pub(super) const fn note_on(
    channel: MidiChannel,
    key: MidiNote,
    velocity: MidiVelocityByte,
) -> [u8; 3] {
    [status(0x90, channel), key.as_u8(), velocity.as_u8()]
}

pub(super) const fn note_off(channel: MidiChannel, key: MidiNote) -> [u8; 3] {
    [status(0x80, channel), key.as_u8(), 0]
}

/// A message that is no key, excluding the pedal, which belongs to the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct MidiExpression([u8; 3], MidiChannel);

impl MidiExpression {
    pub fn from_bytes(bytes: [u8; 3]) -> Option<Self> {
        let input = Midi1Input::from_bytes(bytes).ok()?;
        match input.event() {
            Midi1Event::PitchBend { .. }
            | Midi1Event::PolyPressure { .. }
            | Midi1Event::ChannelPressure { .. }
            | Midi1Event::Control { .. }
            | Midi1Event::ResetControllers => Some(Self(bytes, input.channel())),
            _ => None,
        }
    }

    /// Whether the value outlives the keys that sound now.
    pub const fn persistent(self) -> bool {
        self.0[0] & 0xf0 != 0xa0
    }
    pub const fn channel(self) -> MidiChannel {
        self.1
    }
    pub const fn reset(channel: MidiChannel) -> Self {
        Self([status(0xb0, channel), 121, 0], channel)
    }
    #[must_use]
    pub fn is_reset(self) -> bool {
        self == Self::reset(self.1)
    }

    /// Whether `previous` has no effect once this message follows it. A reset replaces
    /// every message of its channel, and another message only the one to the same address.
    pub fn replaces(self, previous: Self) -> bool {
        if self.is_reset() {
            return self.1 == previous.1;
        }
        let [status, first, _] = self.0;
        status == previous.0[0]
            && match status & 0xf0 {
                0xe0 | 0xd0 => true,
                0xb0 | 0xa0 => first == previous.0[1],
                _ => false,
            }
    }

    pub(super) fn mapped(self, map: impl FnOnce(MidiNote) -> Option<MidiNote>) -> Option<[u8; 3]> {
        let mut bytes = self.0;
        if bytes[0] & 0xf0 == 0xa0 {
            bytes[1] = map(MidiNote::new(bytes[1]).ok()?)?.as_u8();
        }
        Some(bytes)
    }
}

/// Where the controllers stand, for a new program that has not heard them.
#[derive(Default)]
pub(super) struct Controllers(Vec<MidiExpression>);

impl Controllers {
    pub(super) fn take(&mut self, message: MidiExpression) {
        if message.persistent() {
            self.0.retain(|earlier| !message.replaces(*earlier));
            if !message.is_reset() {
                self.0.push(message);
            }
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = MidiExpression> + '_ {
        self.0.iter().copied()
    }
}
