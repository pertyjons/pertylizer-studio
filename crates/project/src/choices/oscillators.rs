//! Oscillator, noise and wavetable choices.
use super::*;

/// Chaotic system type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ChaoticSystem {
    #[default]
    Rossler,
    Lorenz,
}

impl ChaoticSystem {
    pub const ALL: [Self; 2] = [Self::Rossler, Self::Lorenz];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Rossler => "Rössler",
            Self::Lorenz => "Lorenz",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Rossler => {
                "Rössler attractor — a single-scroll chaotic system with smooth, slowly evolving motion."
            }
            Self::Lorenz => {
                "Lorenz attractor — a two-lobe chaotic system with more turbulent motion."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Rossler => "rossler",
            Self::Lorenz => "lorenz",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|s| s == self).unwrap_or(0)
    }
}

/// Noise color/type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum NoiseType {
    /// White noise - flat spectrum
    #[default]
    White,
    /// Pink noise - -3dB/octave
    Pink,
    /// Brown noise - -6dB/octave
    Brown,
    /// Blue noise - +3dB/octave
    Blue,
    /// Violet noise - +6dB/octave
    Violet,
    /// Clocked linear-feedback shift register noise - retro digital texture
    Lfsr,
    /// SID-inspired chip noise from a 23-bit shift register
    Chip,
}

impl NoiseType {
    pub const ALL: [Self; 7] = [
        Self::White,
        Self::Pink,
        Self::Brown,
        Self::Blue,
        Self::Violet,
        Self::Lfsr,
        Self::Chip,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Pink => "Pink",
            Self::Brown => "Brown",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
            Self::Lfsr => "LFSR",
            Self::Chip => "Chip",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::White => "Flat spectrum, equal energy per frequency — bright, full hiss.",
            Self::Pink => "−3 dB/octave, equal energy per octave — natural, balanced hiss.",
            Self::Brown => "−6 dB/octave — dark, rumbling low-end noise.",
            Self::Blue => "+3 dB/octave — bright, airy hiss tilted toward the highs.",
            Self::Violet => "+6 dB/octave — very bright, sharp high-frequency noise.",
            Self::Lfsr => {
                "Deterministic linear-feedback shift register — gritty retro digital noise (NES-style)."
            }
            Self::Chip => {
                "SID-inspired 23-bit shift register — sparse, metallic chip noise, great for drums and FX."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Pink => "pink",
            Self::Brown => "brown",
            Self::Blue => "blue",
            Self::Violet => "violet",
            Self::Lfsr => "lfsr",
            Self::Chip => "chip",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|t| t == self).unwrap_or(0)
    }
}

/// Anti-aliasing mode for the oscillator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AntiAliasMode {
    /// Polynomial band-limited step (lightweight, good quality)
    #[default]
    PolyBlep,
    /// Minimum-phase band-limited step (higher quality, uses lookup table)
    MinBlep,
    /// No band-limiting — naive (aliased) waveform. Restores the raw, gritty
    /// "SID / lo-fi" edge of an unfiltered 8-bit oscillator.
    Raw,
}

impl AntiAliasMode {
    pub const ALL: [Self; 3] = [Self::PolyBlep, Self::MinBlep, Self::Raw];

    pub fn name(self) -> &'static str {
        match self {
            Self::PolyBlep => "PolyBLEP",
            Self::MinBlep => "MinBLEP",
            Self::Raw => "Raw",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::PolyBlep => "polyblep",
            Self::MinBlep => "minblep",
            Self::Raw => "raw",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(self) -> &'static str {
        match self {
            Self::PolyBlep => {
                "Polynomial band-limited step — lightweight anti-aliasing with good quality."
            }
            Self::MinBlep => {
                "Minimum-phase band-limited step — higher-quality anti-aliasing via a lookup table."
            }
            Self::Raw => {
                "No band-limiting — the raw, aliased waveform for a gritty lo-fi / SID edge."
            }
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::MinBlep,
            2 => Self::Raw,
            _ => Self::PolyBlep,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::PolyBlep => 0,
            Self::MinBlep => 1,
            Self::Raw => 2,
        }
    }
}

/// FM mode for oscillator frequency modulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FmMode {
    /// Exponential FM (pitch-tracking, musical intervals)
    #[default]
    Exponential,
    /// Linear FM (true frequency modulation, can go through zero)
    Linear,
}

impl FmMode {
    pub const ALL: [Self; 2] = [Self::Exponential, Self::Linear];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Exponential => "Exponential",
            Self::Linear => "Linear",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Exponential => {
                "Pitch-tracking FM in musical intervals — modulation stays harmonic across the keyboard."
            }
            Self::Linear => {
                "True linear frequency modulation — can pass through zero for classic DX-style sidebands."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Exponential => "exponential",
            Self::Linear => "linear",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|m| m == self).unwrap_or(0)
    }
}

/// Math oscillator algorithm types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum MathAlgo {
    #[default]
    SineFM,
    TanChaos,
    SuperSaw,
    BitWise,
    WaveFolder,
    Formant,
    PhaseDist,
    Metallic,
    Fractal,
    Chebyshev,
    Bytebeat,
    Lorenz,
    KarplusStrong,
    Walsh,
    Logistic,
    Pulsar,
    Shepard,
    FeedbackFM,
    Vosim,
}

impl MathAlgo {
    pub const ALL: [Self; 19] = [
        Self::SineFM,
        Self::TanChaos,
        Self::SuperSaw,
        Self::BitWise,
        Self::WaveFolder,
        Self::Formant,
        Self::PhaseDist,
        Self::Metallic,
        Self::Fractal,
        Self::Chebyshev,
        Self::Bytebeat,
        Self::Lorenz,
        Self::KarplusStrong,
        Self::Walsh,
        Self::Logistic,
        Self::Pulsar,
        Self::Shepard,
        Self::FeedbackFM,
        Self::Vosim,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::SineFM => "Sine FM",
            Self::TanChaos => "Tan Chaos",
            Self::SuperSaw => "Super Saw",
            Self::BitWise => "BitWise",
            Self::WaveFolder => "Wave Folder",
            Self::Formant => "Formant",
            Self::PhaseDist => "Phase Dist",
            Self::Metallic => "Metallic",
            Self::Fractal => "Fractal",
            Self::Chebyshev => "Chebyshev",
            Self::Bytebeat => "Bytebeat",
            Self::Lorenz => "Lorenz",
            Self::KarplusStrong => "Karplus-Strong",
            Self::Walsh => "Walsh",
            Self::Logistic => "Logistic",
            Self::Pulsar => "Pulsar",
            Self::Shepard => "Shepard",
            Self::FeedbackFM => "Feedback FM",
            Self::Vosim => "VOSIM",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::SineFM => {
                "Two-operator FM: a sine carrier modulated by a sine — DX-style metallic and bell tones."
            }
            Self::TanChaos => {
                "Tangent waveshaping pushed toward chaos — harsh, unstable digital timbres."
            }
            Self::SuperSaw => "Stack of detuned saws — wide, lush supersaw character.",
            Self::BitWise => "Bitwise logic on the phase counter — glitchy, aliased digital tones.",
            Self::WaveFolder => {
                "Sine driven through a wavefolder — rich West-Coast harmonics that grow with drive."
            }
            Self::Formant => {
                "Sine shaped around a movable formant peak — vocal, vowel-like resonance."
            }
            Self::PhaseDist => {
                "Casio-style phase distortion — morphs a sine toward saw and resonant shapes."
            }
            Self::Metallic => "Inharmonic partials — clangorous, bell- and metal-like tones.",
            Self::Fractal => "Self-similar fractal waveform — complex, evolving spectra.",
            Self::Chebyshev => {
                "Chebyshev-polynomial waveshaping — precise control over the harmonic series."
            }
            Self::Bytebeat => {
                "Bytebeat formula (integer math on a sample counter) — lo-fi 8-bit/chiptune textures."
            }
            Self::Lorenz => "Lorenz strange attractor — smooth chaotic, noise-like motion.",
            Self::KarplusStrong => {
                "Karplus-Strong plucked string — tuned, decaying string and percussion tones."
            }
            Self::Walsh => "Walsh functions (square-wave basis) — hard, hollow digital timbres.",
            Self::Logistic => {
                "Logistic-map iteration — chaotic noise that sharpens with the control parameter."
            }
            Self::Pulsar => {
                "Pulsar synthesis — trains of band-limited pulses with strong, movable formants."
            }
            Self::Shepard => "Shepard tone — the illusion of endlessly rising or falling pitch.",
            Self::FeedbackFM => {
                "Single operator feeding back on itself — saw-like, turning noisy as feedback rises."
            }
            Self::Vosim => {
                "VOSIM voice simulation — pulse bursts producing strong formants, vocal and speech-like."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::SineFM => "sine_fm",
            Self::TanChaos => "tan_chaos",
            Self::SuperSaw => "super_saw",
            Self::BitWise => "bitwise",
            Self::WaveFolder => "wave_folder",
            Self::Formant => "formant",
            Self::PhaseDist => "phase_dist",
            Self::Metallic => "metallic",
            Self::Fractal => "fractal",
            Self::Chebyshev => "chebyshev",
            Self::Bytebeat => "bytebeat",
            Self::Lorenz => "lorenz",
            Self::KarplusStrong => "karplus_strong",
            Self::Walsh => "walsh",
            Self::Logistic => "logistic",
            Self::Pulsar => "pulsar",
            Self::Shepard => "shepard",
            Self::FeedbackFM => "feedback_fm",
            Self::Vosim => "vosim",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "sine_fm" => Some(Self::SineFM),
            "tan_chaos" => Some(Self::TanChaos),
            "super_saw" => Some(Self::SuperSaw),
            "bitwise" => Some(Self::BitWise),
            "wave_folder" => Some(Self::WaveFolder),
            "formant" => Some(Self::Formant),
            "phase_dist" => Some(Self::PhaseDist),
            "metallic" => Some(Self::Metallic),
            "fractal" => Some(Self::Fractal),
            "chebyshev" => Some(Self::Chebyshev),
            "bytebeat" => Some(Self::Bytebeat),
            "lorenz" => Some(Self::Lorenz),
            "karplus_strong" => Some(Self::KarplusStrong),
            "walsh" => Some(Self::Walsh),
            "logistic" => Some(Self::Logistic),
            "pulsar" => Some(Self::Pulsar),
            "shepard" => Some(Self::Shepard),
            "feedback_fm" => Some(Self::FeedbackFM),
            "vosim" => Some(Self::Vosim),
            _ => None,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|a| a == self).unwrap_or(0)
    }
}

/// Oscillator waveform types.
/// Note: Noise waveforms have been moved to the dedicated NoiseGenerator module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Waveform {
    #[default]
    Sine,
    Triangle,
    Sawtooth,
    Square,
    Pulse,
    DsfSaw,
}

impl Waveform {
    pub const ALL: [Self; 6] = [
        Self::Sine,
        Self::Triangle,
        Self::Sawtooth,
        Self::Square,
        Self::Pulse,
        Self::DsfSaw,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Sawtooth => "Sawtooth",
            Self::Square => "Square",
            Self::Pulse => "Pulse",
            Self::DsfSaw => "DSF Saw",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Sine => "Pure fundamental with no harmonics — smooth and hollow.",
            Self::Triangle => "Odd harmonics rolling off steeply — soft and slightly hollow.",
            Self::Sawtooth => {
                "Every harmonic present — bright and buzzy, the classic analog lead/bass wave."
            }
            Self::Square => "Odd harmonics only — hollow and woody (a 50% pulse).",
            Self::Pulse => "Rectangular wave with adjustable pulse width — thin and nasal.",
            Self::DsfSaw => {
                "Discrete-summation saw with a controllable harmonic count — band-limited and smooth."
            }
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Sawtooth => "sawtooth",
            Self::Square => "square",
            Self::Pulse => "pulse",
            Self::DsfSaw => "dsf_saw",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "sine" => Some(Self::Sine),
            "triangle" => Some(Self::Triangle),
            "sawtooth" => Some(Self::Sawtooth),
            "square" => Some(Self::Square),
            "pulse" => Some(Self::Pulse),
            "dsf_saw" => Some(Self::DsfSaw),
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

/// Mechanical noise type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MechanicalNoiseType {
    /// Key down noise
    #[default]
    KeyDown,
    /// Key release noise
    KeyUp,
    /// Damper pedal noise
    Pedal,
    /// Hammer strike
    Hammer,
}

impl MechanicalNoiseType {
    pub const ALL: [Self; 4] = [Self::KeyDown, Self::KeyUp, Self::Pedal, Self::Hammer];

    pub fn name(&self) -> &'static str {
        match self {
            Self::KeyDown => "Key Down",
            Self::KeyUp => "Key Up",
            Self::Pedal => "Pedal",
            Self::Hammer => "Hammer",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::KeyDown => "Key-press mechanical noise — the thud as a key is pressed.",
            Self::KeyUp => "Key-release mechanical noise — the click as a key returns.",
            Self::Pedal => "Damper-pedal mechanism noise.",
            Self::Hammer => "Hammer-strike noise against the string.",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::KeyDown => "key_down",
            Self::KeyUp => "key_up",
            Self::Pedal => "pedal",
            Self::Hammer => "hammer",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|t| t == self).unwrap_or(0)
    }
}

/// Sub-oscillator octave offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SubOscOctave {
    /// One octave down (-1)
    #[default]
    MinusOne,
    /// Two octaves down (-2)
    MinusTwo,
}

impl SubOscOctave {
    pub const ALL: [Self; 2] = [Self::MinusOne, Self::MinusTwo];

    pub fn name(&self) -> &'static str {
        match self {
            Self::MinusOne => "-1 Oct",
            Self::MinusTwo => "-2 Oct",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::MinusOne => "One octave below the main oscillator.",
            Self::MinusTwo => "Two octaves below the main oscillator.",
        }
    }

    /// Get the frequency divisor for this octave.
    pub fn divisor(self) -> f32 {
        match self {
            Self::MinusOne => 2.0,
            Self::MinusTwo => 4.0,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|o| o == self).unwrap_or(0)
    }
}

/// Sub-oscillator waveform types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SubOscWaveform {
    /// Pure sine - smooth, fundamental bass
    #[default]
    Sine,
    /// Triangle wave - soft, rounded bass with a few odd harmonics
    Triangle,
    /// Sawtooth wave - bright, full harmonic spectrum
    Sawtooth,
    /// Square wave - punchy, full harmonics
    Square,
    /// 25% pulse - hollow, distinctive character
    Pulse25,
    /// Band-limited DSF sawtooth - bright but alias-free
    DsfSaw,
}

impl SubOscWaveform {
    pub const ALL: [Self; 6] = [
        Self::Sine,
        Self::Triangle,
        Self::Sawtooth,
        Self::Square,
        Self::Pulse25,
        Self::DsfSaw,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Sawtooth => "Saw",
            Self::Square => "Square",
            Self::Pulse25 => "Pulse 25%",
            Self::DsfSaw => "DSF Saw",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Sine => "Pure sine — a smooth, clean fundamental for deep bass.",
            Self::Triangle => "Triangle — soft and rounded, with gentle odd harmonics.",
            Self::Sawtooth => "Sawtooth — bright, with the full harmonic series.",
            Self::Square => "Square wave — punchy, with full odd harmonics.",
            Self::Pulse25 => "25% pulse — a hollow, reedy character.",
            Self::DsfSaw => "DSF saw — bright like a sawtooth but band-limited (alias-free).",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Sawtooth => "sawtooth",
            Self::Square => "square",
            Self::Pulse25 => "pulse25",
            Self::DsfSaw => "dsf_saw",
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|w| w == self).unwrap_or(0)
    }
}

/// Available wavetable banks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum WavetableSelect {
    /// Sine -> Triangle -> Saw -> Square morph
    #[default]
    Basic,
    /// 1 to 32 harmonics additive
    Harmonics,
    /// Pulse width 50% -> 5%
    Pwm,
    /// Vowel formants a/e/i/o/u
    Formant,
    /// Mathematical waveforms
    Digital,
    /// Soft analog-style variants
    Warm,
}

impl WavetableSelect {
    pub const ALL: [Self; 6] = [
        Self::Basic,
        Self::Harmonics,
        Self::Pwm,
        Self::Formant,
        Self::Digital,
        Self::Warm,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::Harmonics => "Harmonics",
            Self::Pwm => "PWM",
            Self::Formant => "Formant",
            Self::Digital => "Digital",
            Self::Warm => "Warm",
        }
    }

    /// One-line description for tooltips, JSON schema, and MCP discovery.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Basic => "Morphs sine → triangle → saw → square across the scan.",
            Self::Harmonics => "Additive sweep from 1 to 32 harmonics.",
            Self::Pwm => "Pulse-width morph from 50% down to 5%.",
            Self::Formant => "Vowel formants a/e/i/o/u for vocal timbres.",
            Self::Digital => "Mathematical, hard-edged digital waveforms.",
            Self::Warm => "Soft, analog-style waveform variants.",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Harmonics => "harmonics",
            Self::Pwm => "pwm",
            Self::Formant => "formant",
            Self::Digital => "digital",
            Self::Warm => "warm",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "basic" => Some(Self::Basic),
            "harmonics" => Some(Self::Harmonics),
            "pwm" => Some(Self::Pwm),
            "formant" => Some(Self::Formant),
            "digital" => Some(Self::Digital),
            "warm" => Some(Self::Warm),
            _ => None,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn index(&self) -> usize {
        Self::ALL.iter().position(|t| t == self).unwrap_or(0)
    }
}
