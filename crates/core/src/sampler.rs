//! Choices of the sampler.

use crate::choice::choice;

choice! {
    /// Playback direction.
    PlayDirection {
        #[default]
        Forward = "Forward", "Plays from the start to the end.";
        Reverse = "Reverse", "Plays from the end to the start.";
        PingPong = "Ping-pong", "Plays forward, then back and forth inside the loop.";
    }
}

choice! {
    /// Playback mode — how the sample responds to `NoteOn`/`NoteOff`.
    SamplerPlayMode {
        OneShot = "One-shot", "Plays the whole sample, also after the key is released.";
        #[default]
        Sustain = "Sustain", "Plays once and fades when the key is released.";
        Loop = "Loop", "Repeats the loop until the key is released, then fades.";
    }
}
