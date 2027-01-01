//! The keys of this MIDI input that are down, and the channel modes that end them.
use super::*;

/// A key that is down, and what it plays.
pub(super) struct Hold<T> {
    pub channel: MidiChannel,
    pub key: MidiNote,
    /// The key is up, and only the pedal holds it.
    pub latched: bool,
    pub target: T,
}

/// In the order of the presses. A release ends the oldest press of its key.
pub(super) struct Holds<T>(pub Vec<Hold<T>>);
impl<T> Default for Holds<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}
impl<T> Holds<T> {
    /// The press that a release of this key belongs to.
    pub(super) fn pressed(&self, channel: MidiChannel, key: MidiNote) -> Option<usize> {
        self.0
            .iter()
            .position(|held| !held.latched && held.channel == channel && held.key == key)
    }

    /// Takes out a press that only the pedal holds, since the same key is played again.
    pub(super) fn take_latched(&mut self, channel: MidiChannel, key: MidiNote) -> Option<Hold<T>> {
        let index = self
            .0
            .iter()
            .position(|held| held.latched && held.channel == channel && held.key == key)?;
        Some(self.0.remove(index))
    }

    /// Takes out the next key that `mode` ends. The pedal keeps the others.
    pub(super) fn take_ended(
        &mut self,
        channel: MidiChannel,
        mode: Mode,
        pedal: bool,
    ) -> Option<Hold<T>> {
        let index = self
            .0
            .iter_mut()
            .position(|held| held.channel == channel && mode.release(&mut held.latched, pedal))?;
        Some(self.0.remove(index))
    }
}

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
    fn release(self, latched: &mut bool, pedal: bool) -> bool {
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
