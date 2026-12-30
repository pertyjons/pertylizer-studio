//! Choices of the notes.

use crate::choice::choice;

choice! {
    /// How the pitch moves in a glide.
    #[serde(rename_all = "snake_case")]
    GlideInterpolation {
        #[default]
        Continuous = "Continuous", "Moves evenly in pitch.";
        Stepped = "Stepped", "Moves in whole semitones.";
    }
}

choice! {
    /// The shape of the vibrato of a note.
    #[serde(rename_all = "snake_case")]
    VibratoShape {
        #[default]
        Sine = "Sine", "Moves smoothly up and down.";
        Triangle = "Triangle", "Moves evenly up and down.";
        Square = "Square", "Jumps between two pitches.";
        Saw = "Saw", "Rises evenly and falls at once.";
    }
}
