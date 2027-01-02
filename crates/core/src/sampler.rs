//! Choices of the sampler.

use crate::choice::choice;

/// Maximum admitted duration for sample-backed convolution impulse responses (seconds).
pub const CONVOLVER_MAX_IR_SECONDS: f64 = 4.0;
/// Minimum PCM frame count admitted by the granular oscillator at playback rate.
pub const GRANULAR_MIN_FRAMES: usize = 32;
/// Maximum admitted duration for sample-backed granular oscillators (seconds, device-rate independent).
pub const GRANULAR_MAX_SECONDS: f64 = 120.0;
/// Maximum wave count admitted for custom PCM wavetables.
pub const WAVETABLE_MAX_WAVES: usize = 256;

/// Maximum admitted sample-backed convolver IR length in frames at `sample_rate_hz`.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn convolver_max_ir_frames(sample_rate_hz: f64) -> usize {
    if !sample_rate_hz.is_finite() || sample_rate_hz <= 0.0 {
        return 0;
    }
    (CONVOLVER_MAX_IR_SECONDS * sample_rate_hz).round() as usize
}

/// Maximum admitted granular PCM sample length in frames at `sample_rate_hz`.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn granular_max_frames(sample_rate_hz: f64) -> usize {
    if !sample_rate_hz.is_finite() || sample_rate_hz <= 0.0 {
        return 0;
    }
    (GRANULAR_MAX_SECONDS * sample_rate_hz).round() as usize
}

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
