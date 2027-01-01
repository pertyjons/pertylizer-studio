//! Choices of the sampler.

use crate::choice::choice;

choice! {
    /// Playback direction.
    PlayDirection {
        #[default]
        Forward = "Forward", "Plays forward.";
        Reverse = "Reverse", "Plays backward.";
        PingPong = "Ping-pong", "Plays forward. In Loop mode, moves back and forth inside the loop, without its crossfade.";
    }
}

choice! {
    /// Playback mode — how the sample responds to `NoteOn`/`NoteOff`.
    SamplerPlayMode {
        OneShot = "One-shot", "Plays to the end, also after the key is released.";
        #[default]
        Sustain = "Sustain", "Plays once and fades when the key is released.";
        Loop = "Loop", "Repeats the loop until the key is released, then fades.";
    }
}
