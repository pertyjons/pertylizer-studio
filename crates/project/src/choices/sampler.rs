//! Sampler play modes and directions.
use super::*;

/// Playback direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlayDirection {
    #[default]
    Forward,
    Reverse,
    PingPong,
}

/// Playback mode — how the sample responds to `NoteOn`/`NoteOff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SamplerPlayMode {
    /// Play the full sample regardless of `NoteOff` (drums, one-hit SFX).
    OneShot,
    /// Play until `NoteOff`, then stop. Default for melodic samples.
    #[default]
    Sustain,
    /// Loop within the loop region until `NoteOff`, then release.
    Loop,
}
