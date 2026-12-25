//! Saved channel requests and the separately derived V1 cell selection.
#[path = "../snapshot_storage/mod_grid/midi.rs"]
mod snapshot_backing;

use perty_core::MidiChannel;
use serde::{Deserialize, Serialize};

use crate::document::MidiChannelSelection;

/// Component version 2 rejects the previous one-based-only prototype.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
#[must_use]
pub struct ModMidiCcVersion;

#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("unsupported Mod Grid MIDI CC version; expected 2")]
pub struct ModMidiCcVersionError;
impl TryFrom<u32> for ModMidiCcVersion {
    type Error = ModMidiCcVersionError;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if value == 2 {
            Ok(Self)
        } else {
            Err(ModMidiCcVersionError)
        }
    }
}
impl From<ModMidiCcVersion> for u32 {
    fn from(_: ModMidiCcVersion) -> Self {
        2
    }
}

/// The complete saved zero-based u8 request, including values above 15.
/// Deriving its effective cell never replaces this authored value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ModMidiChannelRequest(u8);
impl ModMidiChannelRequest {
    pub const fn new(value: u8) -> Self {
        Self(value)
    }
    pub const fn as_u8(self) -> u8 {
        self.0
    }
    /// V1 reads the channel cell at min(request, 15). The returned domain
    /// channel uses one-based numbering; the original request stays unchanged.
    pub const fn effective_channel(self) -> MidiChannel {
        let one_based = if self.0 > 15 { 16 } else { self.0 + 1 };
        match MidiChannel::new(one_based) {
            Ok(channel) => channel,
            Err(_) => MidiChannel::MAX,
        }
    }
}

/// Authored omni or a complete saved channel request, distinct from a resolved
/// one-based MIDI channel and from an instrument's channel selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModMidiChannelSelection {
    Omni {},
    ChannelRequest(ModMidiChannelRequest),
}
impl ModMidiChannelSelection {
    /// Explicitly derive the read selector without changing authored storage.
    pub const fn effective(self) -> MidiChannelSelection {
        match self {
            Self::Omni {} => MidiChannelSelection::Omni {},
            Self::ChannelRequest(request) => {
                MidiChannelSelection::Channel(request.effective_channel())
            }
        }
    }
}
