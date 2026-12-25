//! Recommended travel for instrument setting controls.
//!
//! These are editing recommendations in native units, not validation. The
//! project format and its operations accept wider values, so an editor widens
//! its control to hold an imported value outside this travel.
use super::parameter_domains::NativeRange;

/// Semitones, two octaves either way.
pub const TRANSPOSE: NativeRange = NativeRange::new(-24.0, 24.0, true, true);
/// Cents.
pub const UNISON_DETUNE: NativeRange = NativeRange::new(0.0, 100.0, true, true);
/// Voices, matching the default engine profile's limits per instrument.
pub const MAX_VOICES: NativeRange = NativeRange::new(1.0, 128.0, true, true);
/// Seconds, the travel registered for oscillator glide times.
pub const GLIDE: NativeRange = NativeRange::new(0.0, 2.0, true, true);
/// Linear gain, up to about 12 dB of boost.
pub const TRIM: NativeRange = NativeRange::new(0.0, 4.0, true, true);
/// Octaves the preview keyboard can be shifted.
pub const PREVIEW_OCTAVE: NativeRange = NativeRange::new(-2.0, 4.0, true, true);

#[cfg(test)]
mod tests;
