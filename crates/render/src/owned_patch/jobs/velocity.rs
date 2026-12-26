use perty_project::notes::NoteVelocity;

/// Validated non-zero MIDI 1 7-bit velocity byte (`1..=127`).
///
/// MIDI 1 reserves velocity byte `0` for `NoteOff`. Normalized authored velocities
/// strictly above `0.0` are explicitly quantized to `1..=127` with floor `1` so very
/// soft authored notes remain audible rather than turning into synthetic note-offs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct MidiVelocityByte(u8);

impl MidiVelocityByte {
    pub const MAX: Self = Self(127);
    pub fn from_note_velocity(velocity: NoteVelocity) -> Option<Self> {
        let normalized = velocity.as_unit().as_normalized().as_f32();
        if normalized <= 0.0 || !normalized.is_finite() {
            return None;
        }
        // Proven in 1.0..=127.0 after `.round().clamp(1.0, 127.0)`.
        #[allow(clippy::cast_possible_truncation)]
        let byte = (normalized * 127.0).round().clamp(1.0, 127.0) as u8;
        Some(Self(byte))
    }

    pub const fn as_u8(self) -> u8 {
        self.0
    }
}
