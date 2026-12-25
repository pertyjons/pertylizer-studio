//! Modulation, scale, easing and polarity choices.
use super::*;

/// Scale type for Turing Machine quantization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TuringScale {
    #[default]
    Chromatic,
    Major,
    Minor,
    Pentatonic,
}

impl TuringScale {
    pub const ALL: [Self; 4] = [Self::Chromatic, Self::Major, Self::Minor, Self::Pentatonic];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Chromatic => "Chromatic",
            Self::Major => "Major",
            Self::Minor => "Minor",
            Self::Pentatonic => "Pentatonic",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Chromatic => "All twelve semitones — unquantized pitch range.",
            Self::Major => "Quantizes generated pitches to the major scale.",
            Self::Minor => "Quantizes generated pitches to the natural minor scale.",
            Self::Pentatonic => "Quantizes to the five-note pentatonic scale — always consonant.",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Chromatic => "chromatic",
            Self::Major => "major",
            Self::Minor => "minor",
            Self::Pentatonic => "pentatonic",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|s| s == self).unwrap_or(0)
    }
}

/// Easing curve type (Penner-style "ease out" curves).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum EasingCurve {
    #[default]
    Linear,
    QuadOut,
    CubicOut,
    QuartOut,
    QuintOut,
    ExpoOut,
    CircOut,
    BackOut,
    ElasticOut,
    BounceOut,
}

impl EasingCurve {
    pub const ALL: [Self; 10] = [
        Self::Linear,
        Self::QuadOut,
        Self::CubicOut,
        Self::QuartOut,
        Self::QuintOut,
        Self::ExpoOut,
        Self::CircOut,
        Self::BackOut,
        Self::ElasticOut,
        Self::BounceOut,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::QuadOut => "Quad Out",
            Self::CubicOut => "Cubic Out",
            Self::QuartOut => "Quart Out",
            Self::QuintOut => "Quint Out",
            Self::ExpoOut => "Expo Out",
            Self::CircOut => "Circ Out",
            Self::BackOut => "Back Out",
            Self::ElasticOut => "Elastic Out",
            Self::BounceOut => "Bounce Out",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Linear => "Constant-rate ramp — a straight line from start to end.",
            Self::QuadOut => "Quadratic ease-out — fast start, gentle settle.",
            Self::CubicOut => "Cubic ease-out — stronger deceleration than quadratic.",
            Self::QuartOut => "Quartic ease-out — sharp start, long tail.",
            Self::QuintOut => "Quintic ease-out — very sharp start, very long tail.",
            Self::ExpoOut => {
                "Exponential ease-out — near-instant start, smooth exponential settle."
            }
            Self::CircOut => "Circular ease-out — a rounded, gradually slowing arc.",
            Self::BackOut => "Overshoots past the target, then settles back.",
            Self::ElasticOut => "Springs past the target and oscillates into place.",
            Self::BounceOut => "Bounces against the target before coming to rest.",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::QuadOut => "quad_out",
            Self::CubicOut => "cubic_out",
            Self::QuartOut => "quart_out",
            Self::QuintOut => "quint_out",
            Self::ExpoOut => "expo_out",
            Self::CircOut => "circ_out",
            Self::BackOut => "back_out",
            Self::ElasticOut => "elastic_out",
            Self::BounceOut => "bounce_out",
        }
    }

    #[must_use]
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
}

/// Loop mode for the kinetic modulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum KineticLoopMode {
    /// Play once and hold at end value.
    #[default]
    OneShot,
    /// Loop back to start when reaching end.
    Loop,
    /// Alternate direction at each end.
    PingPong,
}

impl KineticLoopMode {
    pub const ALL: [Self; 3] = [Self::OneShot, Self::Loop, Self::PingPong];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::OneShot => "One Shot",
            Self::Loop => "Loop",
            Self::PingPong => "Ping Pong",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::OneShot => "Plays the curve once and holds at the end value.",
            Self::Loop => "Restarts from the beginning each time it reaches the end.",
            Self::PingPong => "Reverses direction at each end for back-and-forth motion.",
        }
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::OneShot => "one_shot",
            Self::Loop => "loop",
            Self::PingPong => "ping_pong",
        }
    }

    #[must_use]
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }
}

/// LFO waveform types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum LfoWaveform {
    #[default]
    Sine,
    Triangle,
    Sawtooth,
    Square,
    SampleAndHold,
    /// Smooth random: continuous random modulation without discontinuities.
    /// Algorithm source: <https://github.com/bdejong/musicdsp/blob/master/source/Synthesis/269-smooth-random-lfo-generator.rst>
    SmoothRandom,
}

impl LfoWaveform {
    pub const ALL: [Self; 6] = [
        Self::Sine,
        Self::Triangle,
        Self::Sawtooth,
        Self::Square,
        Self::SampleAndHold,
        Self::SmoothRandom,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Sawtooth => "Sawtooth",
            Self::Square => "Square",
            Self::SampleAndHold => "Sample & Hold",
            Self::SmoothRandom => "Smooth Random",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Sine => "Smooth sinusoidal sweep up and down.",
            Self::Triangle => "Linear ramp up then down — even, symmetric motion.",
            Self::Sawtooth => "Linear ramp that resets sharply — ramp-style modulation.",
            Self::Square => "Instant switch between two levels — on/off, trill-like.",
            Self::SampleAndHold => "Random stepped value held each cycle — classic S&H jitter.",
            Self::SmoothRandom => {
                "Continuously interpolated random motion — drifting, with no sudden jumps."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Sawtooth => "sawtooth",
            Self::Square => "square",
            Self::SampleAndHold => "sample_and_hold",
            Self::SmoothRandom => "smooth_random",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "sine" => Some(Self::Sine),
            "triangle" => Some(Self::Triangle),
            "sawtooth" => Some(Self::Sawtooth),
            "square" => Some(Self::Square),
            "sample_and_hold" | "s&h" => Some(Self::SampleAndHold),
            "smooth_random" | "random" => Some(Self::SmoothRandom),
            _ => None,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|w| w == self).unwrap_or(0)
    }
}

/// A *true macro* source — a named per-voice scalar with no `ModuleId`
/// (it is not a module output). The six decided macros.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MacroSource {
    Velocity,
    NoteNumber,
    Aftertouch,
    ModWheel,
    PitchBend,
    PolyAftertouch,
}

impl MacroSource {
    pub const ALL: [Self; 6] = [
        Self::Velocity,
        Self::NoteNumber,
        Self::Aftertouch,
        Self::ModWheel,
        Self::PitchBend,
        Self::PolyAftertouch,
    ];

    /// Stable id (matches the legacy `ModSource` id for these macros).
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

    #[must_use]
    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|m| m.id() == s)
    }
}

/// Grid size for the mod matrix display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ModMatrixGridSize {
    /// 1x1 grid (1 slot).
    Grid1x1,
    /// 2x2 grid (4 slots).
    #[default]
    Grid2x2,
    /// 3x3 grid (9 slots).
    Grid3x3,
    /// 4x4 grid (16 slots).
    Grid4x4,
}

impl ModMatrixGridSize {
    pub const ALL: [Self; 4] = [Self::Grid1x1, Self::Grid2x2, Self::Grid3x3, Self::Grid4x4];

    /// Number of visible positions for this display grid size.
    #[must_use]
    pub const fn slot_count(self) -> usize {
        match self {
            Self::Grid1x1 => 1,
            Self::Grid2x2 => 4,
            Self::Grid3x3 => 9,
            Self::Grid4x4 => 16,
        }
    }

    /// Grid dimension (columns = rows).
    #[must_use]
    pub const fn grid_dimension(self) -> usize {
        match self {
            Self::Grid1x1 => 1,
            Self::Grid2x2 => 2,
            Self::Grid3x3 => 3,
            Self::Grid4x4 => 4,
        }
    }

    /// Display name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Grid1x1 => "1\u{d7}1",
            Self::Grid2x2 => "2\u{d7}2",
            Self::Grid3x3 => "3\u{d7}3",
            Self::Grid4x4 => "4\u{d7}4",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Grid1x1 => "1\u{d7}1 grid — 1 visible position.",
            Self::Grid2x2 => "2\u{d7}2 grid — 4 visible positions.",
            Self::Grid3x3 => "3\u{d7}3 grid — 9 visible positions.",
            Self::Grid4x4 => "4\u{d7}4 grid — 16 visible positions.",
        }
    }

    /// Identifier string.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Grid1x1 => "1x1",
            Self::Grid2x2 => "2x2",
            Self::Grid3x3 => "3x3",
            Self::Grid4x4 => "4x4",
        }
    }

    /// Create from index (0-3).
    #[must_use]
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// Get the index (0-3).
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|g| *g == self).unwrap_or(0)
    }
}

/// Signal polarity (normal or inverted).
///
/// Used for inverting modulation, panning direction, etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Polarity {
    /// Normal polarity.
    #[default]
    Normal,
    /// Inverted polarity (signal * -1).
    Inverted,
}

impl Polarity {
    /// Check if inverted.
    #[inline]
    #[must_use]
    pub const fn is_inverted(self) -> bool {
        matches!(self, Self::Inverted)
    }

    /// Check if normal (not inverted).
    #[inline]
    #[must_use]
    pub const fn is_normal(self) -> bool {
        matches!(self, Self::Normal)
    }

    /// Toggle between normal and inverted.
    #[inline]
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Normal => Self::Inverted,
            Self::Inverted => Self::Normal,
        }
    }

    /// Get the multiplier for this polarity.
    #[inline]
    #[must_use]
    pub const fn multiplier(self) -> f32 {
        match self {
            Self::Normal => 1.0,
            Self::Inverted => -1.0,
        }
    }
}

impl From<bool> for Polarity {
    fn from(inverted: bool) -> Self {
        if inverted {
            Self::Inverted
        } else {
            Self::Normal
        }
    }
}
