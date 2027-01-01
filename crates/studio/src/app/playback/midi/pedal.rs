//! Channel modes affect only the keys from this MIDI input.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Sustain(bool),
    Reset,
    AllNotesOff,
    AllSoundOff,
}

impl Mode {
    pub(super) fn from_event(event: CaptureSourceEvent) -> Option<Self> {
        match event {
            CaptureSourceEvent::SustainPedal { pressed } => Some(Self::Sustain(pressed)),
            CaptureSourceEvent::UnsupportedMidi {
                status,
                data1,
                data2: 0,
            } if status & 0xf0 == 0xb0 => match data1 {
                120 => Some(Self::AllSoundOff),
                121 => Some(Self::Reset),
                123 => Some(Self::AllNotesOff),
                _ => None,
            },
            _ => None,
        }
    }

    pub(super) fn apply(self, channel: MidiChannel, pedals: &mut BTreeSet<MidiChannel>) {
        match self {
            Self::Sustain(true) => {
                pedals.insert(channel);
            }
            Self::Sustain(false) | Self::Reset => {
                pedals.remove(&channel);
            }
            Self::AllNotesOff | Self::AllSoundOff => {}
        }
    }

    /// The caller removes a key when it no longer has a physical or pedal hold.
    pub(super) fn release(self, latched: &mut bool, pedal: bool) -> bool {
        match self {
            Self::AllSoundOff => true,
            Self::AllNotesOff => {
                *latched = pedal;
                !pedal
            }
            Self::Reset | Self::Sustain(false) => *latched,
            Self::Sustain(true) => false,
        }
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Sustain(true) => "Sustain down",
            Self::Sustain(false) => "Sustain up",
            Self::Reset => "Reset controllers",
            Self::AllNotesOff => "All notes off",
            Self::AllSoundOff => "All sound off",
        })
    }
}
