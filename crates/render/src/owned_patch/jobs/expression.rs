//! Non-key messages accepted by the live stream, excluding the host-owned pedal.
use perty_core::midi::{MidiChannel, MidiNote};
use perty_engine::midi_input::{Midi1Event, Midi1Input};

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

    pub const fn persistent(self) -> bool {
        self.0[0] & 0xf0 != 0xa0
    }
    pub const fn channel(self) -> MidiChannel {
        self.1
    }
    pub const fn reset(channel: MidiChannel) -> Self {
        Self([0xb0 | (channel.as_u8() - 1), 121, 0], channel)
    }

    /// Only consecutive updates to one address can replace one another.
    pub fn replaces(self, previous: Self) -> bool {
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
