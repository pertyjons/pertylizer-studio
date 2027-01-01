//! Three-byte MIDI 1 input, as the live stream takes it.
use crate::controller::{BipolarValue, MidiCcNumber};
use crate::quantities::NormalizedValue;
use crate::quantities::{MidiChannel, MidiNote, UnitError, Velocity};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum MidiInputError {
    #[error("MIDI data bytes must be 0..=127")]
    InvalidMidi,
    #[error("the MIDI message is not supported")]
    UnsupportedMidi,
    #[error(transparent)]
    Unit(#[from] UnitError),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Midi1Event {
    NoteOn {
        key: MidiNote,
        velocity: Velocity,
    },
    KeyRelease {
        key: MidiNote,
        velocity: Velocity,
    },
    Sustain {
        down: bool,
    },
    PitchBend {
        value: BipolarValue,
    },
    ResetControllers,
    Control {
        number: MidiCcNumber,
        value: BipolarValue,
    },
    ChannelPressure {
        value: BipolarValue,
    },
    PolyPressure {
        key: MidiNote,
        value: NormalizedValue,
    },
}

/// Validated supported three-byte MIDI 1 input. Construction never clamps invalid bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct Midi1Input {
    channel: MidiChannel,
    event: Midi1Event,
}
impl Midi1Input {
    pub fn from_bytes(bytes: [u8; 3]) -> Result<Self, MidiInputError> {
        let [status, first, second] = bytes;
        if first > 127 || second > 127 {
            return Err(MidiInputError::InvalidMidi);
        }
        let event = match status & 0xf0 {
            0x80 => Midi1Event::KeyRelease {
                key: MidiNote::new(first)?,
                velocity: midi_velocity(second)?,
            },
            0x90 if second == 0 => Midi1Event::KeyRelease {
                key: MidiNote::new(first)?,
                velocity: Velocity::SILENT,
            },
            0x90 => Midi1Event::NoteOn {
                key: MidiNote::new(first)?,
                velocity: midi_velocity(second)?,
            },
            0xb0 if first == 64 => Midi1Event::Sustain { down: second >= 64 },
            0xb0 if first == 121 && second == 0 => Midi1Event::ResetControllers,
            0xb0 if first < 120 => Midi1Event::Control {
                number: MidiCcNumber::new(first)?,
                value: BipolarValue::new(f32::from(second) / 127.0)?,
            },
            0xd0 if second == 0 => Midi1Event::ChannelPressure {
                value: BipolarValue::new(f32::from(first) / 127.0)?,
            },
            0xa0 => Midi1Event::PolyPressure {
                key: MidiNote::new(first)?,
                value: NormalizedValue::new(f32::from(second) / 127.0)?,
            },
            0xe0 => {
                let raw = u16::from(first) | (u16::from(second) << 7);
                let value = (f32::from(raw) - 8192.0) / if raw < 8192 { 8192.0 } else { 8191.0 };
                Midi1Event::PitchBend {
                    value: BipolarValue::new(value)?,
                }
            }
            _ => return Err(MidiInputError::UnsupportedMidi),
        };
        // The status nibble is 0..=15, mapping to MIDI channels 1..=16.
        let channel = MidiChannel::from_zero_based(status & 0x0f)?;
        Ok(Self { channel, event })
    }
    pub const fn channel(self) -> MidiChannel {
        self.channel
    }
    pub const fn event(self) -> Midi1Event {
        self.event
    }
}
fn midi_velocity(value: u8) -> Result<Velocity, UnitError> {
    Velocity::from_midi_u7(value)
}
