//! Choices of the modulators.

use crate::choice::choice;

choice! {
    /// LFO waveform types.
    LfoWaveform {
        #[default]
        Sine = "Sine", "Smooth sinusoidal sweep up and down.";
        Triangle = "Triangle", "Linear ramp up then down — even, symmetric motion.";
        Sawtooth = "Sawtooth", "Linear ramp that resets sharply — ramp-style modulation.";
        Square = "Square", "Instant switch between two levels — on/off, trill-like.";
        SampleAndHold = "Sample & Hold", "Random stepped value held each cycle — classic S&H jitter.";
        SmoothRandom = "Smooth Random", "Continuously interpolated random motion — drifting, with no sudden jumps.";
    }
}

choice! {
    /// Easing curve type (Penner-style "ease out" curves).
    EasingCurve {
        #[default]
        Linear = "Linear", "Constant-rate ramp — a straight line from start to end.";
        QuadOut = "Quad Out", "Quadratic ease-out — fast start, gentle settle.";
        CubicOut = "Cubic Out", "Cubic ease-out — stronger deceleration than quadratic.";
        QuartOut = "Quart Out", "Quartic ease-out — sharp start, long tail.";
        QuintOut = "Quint Out", "Quintic ease-out — very sharp start, very long tail.";
        ExpoOut = "Expo Out", "Exponential ease-out — near-instant start, smooth exponential settle.";
        CircOut = "Circ Out", "Circular ease-out — a rounded, gradually slowing arc.";
        BackOut = "Back Out", "Overshoots past the target, then settles back.";
        ElasticOut = "Elastic Out", "Springs past the target and oscillates into place.";
        BounceOut = "Bounce Out", "Bounces against the target before coming to rest.";
    }
}

choice! {
    /// Loop mode for the kinetic modulator.
    KineticLoopMode {
        #[default]
        OneShot = "One Shot", "Plays the curve once and holds at the end value.";
        Loop = "Loop", "Restarts from the beginning each time it reaches the end.";
        PingPong = "Ping Pong", "Reverses direction at each end for back-and-forth motion.";
    }
}

choice! {
    /// Scale type for Turing Machine quantization.
    TuringScale {
        #[default]
        Chromatic = "Chromatic", "All twelve semitones — unquantized pitch range.";
        Major = "Major", "Quantizes generated pitches to the major scale.";
        Minor = "Minor", "Quantizes generated pitches to the natural minor scale.";
        Pentatonic = "Pentatonic", "Quantizes to the five-note pentatonic scale — always consonant.";
    }
}

choice! {
    /// Signal polarity (normal or inverted).
    ///
    /// Used for inverting modulation, panning direction, etc.
    Polarity {
        #[default]
        Normal = "Normal", "The signal as it is.";
        Inverted = "Inverted", "The signal with its sign changed.";
    }
}

impl LfoWaveform {
    /// Whether the shape draws random values.
    #[must_use]
    pub const fn needs_seed(self) -> bool {
        matches!(self, Self::SampleAndHold | Self::SmoothRandom)
    }
}

impl Polarity {
    /// `1.0` or `-1.0`.
    #[must_use]
    pub const fn multiplier(self) -> f32 {
        match self {
            Self::Normal => 1.0,
            Self::Inverted => -1.0,
        }
    }
}

/// A value of the whole voice that can modulate a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MacroSource {
    /// How hard the key was struck.
    Velocity,
    /// Which key was struck.
    NoteNumber,
    /// The pressure on the keys together.
    Aftertouch,
    /// The modulation wheel.
    ModWheel,
    /// The pitch wheel.
    PitchBend,
    /// The pressure on this key.
    PolyAftertouch,
}

impl MacroSource {
    /// Every source.
    pub const ALL: [Self; 6] = [
        Self::Velocity,
        Self::NoteNumber,
        Self::Aftertouch,
        Self::ModWheel,
        Self::PitchBend,
        Self::PolyAftertouch,
    ];

    /// The name in a project file.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Velocity => "velocity",
            Self::NoteNumber => "note",
            Self::Aftertouch => "aftertouch",
            Self::ModWheel => "mod_wheel",
            Self::PitchBend => "pitch_bend",
            Self::PolyAftertouch => "poly_aftertouch",
        }
    }

    /// The source with this name in a project file.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|source| source.id() == id)
    }
}

choice! {
    /// How many slots the modulation matrix shows.
    ModMatrixGridSize {
        Grid1x1 = "1×1", "1×1 grid — 1 visible position.";
        #[default]
        Grid2x2 = "2×2", "2×2 grid — 4 visible positions.";
        Grid3x3 = "3×3", "3×3 grid — 9 visible positions.";
        Grid4x4 = "4×4", "4×4 grid — 16 visible positions.";
    }
}

impl ModMatrixGridSize {
    /// The number of slots.
    #[must_use]
    pub const fn slot_count(self) -> usize {
        match self {
            Self::Grid1x1 => 1,
            Self::Grid2x2 => 4,
            Self::Grid3x3 => 9,
            Self::Grid4x4 => 16,
        }
    }
}
