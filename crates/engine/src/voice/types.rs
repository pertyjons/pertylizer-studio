//! Engine-owned executable voice choice enums, register types, and formant tables.

use crate::diagnostics::{OscillatorUnisonError, SidRegisterRange};
use crate::quantities::NormalizedValue;

/// Shared formant frequencies, bandwidths and gains for synthesized vowels (A, E, I, O, U).
pub(crate) mod formant {
    pub(crate) const NUM_VOWELS: usize = 5;
    pub(crate) const NUM_BANDS: usize = 4;

    pub(crate) const FORMANT_FREQ: [[f32; NUM_BANDS]; NUM_VOWELS] = [
        [800.0, 1150.0, 2900.0, 3400.0],
        [350.0, 2000.0, 2800.0, 3600.0],
        [270.0, 2140.0, 3200.0, 3700.0],
        [450.0, 800.0, 2830.0, 3400.0],
        [325.0, 700.0, 2530.0, 3300.0],
    ];

    pub(crate) const FORMANT_BW: [[f32; NUM_BANDS]; NUM_VOWELS] = [
        [80.0, 90.0, 120.0, 180.0],
        [60.0, 100.0, 120.0, 180.0],
        [60.0, 90.0, 100.0, 160.0],
        [70.0, 80.0, 100.0, 180.0],
        [50.0, 60.0, 170.0, 200.0],
    ];

    pub(crate) const FORMANT_GAIN: [[f32; NUM_BANDS]; NUM_VOWELS] = [
        [1.0, 0.5, 0.25, 0.15],
        [1.0, 0.5, 0.2, 0.15],
        [1.0, 0.35, 0.15, 0.13],
        [1.0, 0.35, 0.2, 0.13],
        [1.0, 0.3, 0.15, 0.1],
    ];
}

/// Number of steps or register bits in generative voice modules.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct StepCount(u8);

impl StepCount {
    /// Zero steps.
    pub const ZERO: Self = Self(0);

    /// Construct a step count.
    #[inline]
    pub const fn new(count: u8) -> Self {
        Self(count)
    }

    /// Raw count as `u8`.
    #[inline]
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Raw count as `usize`.
    #[inline]
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }

    /// Raw count as `f32`.
    #[inline]
    #[must_use]
    pub const fn as_f32(self) -> f32 {
        self.0 as f32
    }
}

/// Sub-oscillator waveform types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SubOscWaveform {
    /// Pure sine wave.
    #[default]
    Sine,
    /// Triangle wave.
    Triangle,
    /// Sawtooth wave.
    Sawtooth,
    /// Square wave.
    Square,
    /// 25% pulse wave.
    Pulse25,
    /// Band-limited DSF sawtooth.
    DsfSaw,
}

impl SubOscWaveform {
    /// All supported sub-oscillator waveforms.
    pub const ALL: [Self; 6] = [
        Self::Sine,
        Self::Triangle,
        Self::Sawtooth,
        Self::Square,
        Self::Pulse25,
        Self::DsfSaw,
    ];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Sawtooth => "sawtooth",
            Self::Square => "square",
            Self::Pulse25 => "pulse25",
            Self::DsfSaw => "dsf_saw",
        }
    }
}

/// Sub-oscillator octave offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SubOscOctave {
    /// One octave below (`÷ 2`).
    #[default]
    MinusOne,
    /// Two octaves below (`÷ 4`).
    MinusTwo,
}

impl SubOscOctave {
    /// All supported octave offsets.
    pub const ALL: [Self; 2] = [Self::MinusOne, Self::MinusTwo];

    /// Frequency divisor for this octave offset.
    #[inline]
    #[must_use]
    pub const fn divisor(self) -> f32 {
        match self {
            Self::MinusOne => 2.0,
            Self::MinusTwo => 4.0,
        }
    }
}

/// Carrier waveform types for voice oscillators and ring modulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Waveform {
    /// Pure sine wave.
    #[default]
    Sine,
    /// Triangle wave.
    Triangle,
    /// Sawtooth wave.
    Sawtooth,
    /// Square wave.
    Square,
    /// Pulse wave.
    Pulse,
    /// Band-limited DSF sawtooth.
    DsfSaw,
}

impl Waveform {
    /// All supported waveforms.
    pub const ALL: [Self; 6] = [
        Self::Sine,
        Self::Triangle,
        Self::Sawtooth,
        Self::Square,
        Self::Pulse,
        Self::DsfSaw,
    ];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Sine => "sine",
            Self::Triangle => "triangle",
            Self::Sawtooth => "sawtooth",
            Self::Square => "square",
            Self::Pulse => "pulse",
            Self::DsfSaw => "dsf_saw",
        }
    }
}

/// Mechanical noise transient profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MechanicalNoiseType {
    /// Key press thud.
    #[default]
    KeyDown,
    /// Key release click.
    KeyUp,
    /// Damper pedal noise.
    Pedal,
    /// Hammer strike.
    Hammer,
}

impl MechanicalNoiseType {
    /// All supported mechanical noise profiles.
    pub const ALL: [Self; 4] = [Self::KeyDown, Self::KeyUp, Self::Pedal, Self::Hammer];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::KeyDown => "key_down",
            Self::KeyUp => "key_up",
            Self::Pedal => "pedal",
            Self::Hammer => "hammer",
        }
    }
}

/// Penner easing curve family for `KineticModulator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EasingCurve {
    /// Linear ramp.
    #[default]
    Linear,
    /// Quadratic ease-out.
    QuadOut,
    /// Cubic ease-out.
    CubicOut,
    /// Quartic ease-out.
    QuartOut,
    /// Quintic ease-out.
    QuintOut,
    /// Exponential ease-out.
    ExpoOut,
    /// Circular ease-out.
    CircOut,
    /// Back ease-out with overshoot.
    BackOut,
    /// Elastic ease-out with spring oscillation.
    ElasticOut,
    /// Bounce ease-out.
    BounceOut,
}

impl EasingCurve {
    /// All supported easing curves.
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

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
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
}

/// Loop mode for `KineticModulator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KineticLoopMode {
    /// Play once and hold at end.
    #[default]
    OneShot,
    /// Restart from zero at end.
    Loop,
    /// Reverse direction at each end.
    PingPong,
}

impl KineticLoopMode {
    /// All supported loop modes.
    pub const ALL: [Self; 3] = [Self::OneShot, Self::Loop, Self::PingPong];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::OneShot => "one_shot",
            Self::Loop => "loop",
            Self::PingPong => "ping_pong",
        }
    }
}

/// Chaotic attractor family for `ChaoticOsc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChaoticSystem {
    /// Rössler attractor.
    #[default]
    Rossler,
    /// Lorenz attractor.
    Lorenz,
}

impl ChaoticSystem {
    /// All supported chaotic attractors.
    pub const ALL: [Self; 2] = [Self::Rossler, Self::Lorenz];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Rossler => "rossler",
            Self::Lorenz => "lorenz",
        }
    }
}

/// Synthesis algorithm for `MathOscillator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MathAlgo {
    /// Two-operator sine FM.
    #[default]
    SineFM,
    /// Chaotic tangent waveshaping.
    TanChaos,
    /// Detuned supersaw stack.
    SuperSaw,
    /// Bitwise synthesis.
    BitWise,
    /// Wavefolder.
    WaveFolder,
    /// Formant synthesis.
    Formant,
    /// Phase distortion.
    PhaseDist,
    /// Inharmonic metallic spectrum.
    Metallic,
    /// Fractal synthesis.
    Fractal,
    /// Chebyshev polynomials.
    Chebyshev,
    /// Bytebeat expression.
    Bytebeat,
    /// Lorenz attractor audio oscillator.
    Lorenz,
    /// Karplus-Strong plucked string.
    KarplusStrong,
    /// Walsh functions.
    Walsh,
    /// Logistic map.
    Logistic,
    /// Pulsar synthesis.
    Pulsar,
    /// Shepard tone.
    Shepard,
    /// Feedback FM.
    FeedbackFM,
    /// VOSIM voice simulation.
    Vosim,
}

impl MathAlgo {
    /// All supported math oscillator algorithms.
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

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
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
}

/// Signal polarity (normal or inverted).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Polarity {
    /// Normal polarity (`+1`).
    #[default]
    Normal,
    /// Inverted polarity (`-1`).
    Inverted,
}

impl Polarity {
    /// Whether this polarity is inverted.
    #[inline]
    #[must_use]
    pub const fn is_inverted(self) -> bool {
        matches!(self, Self::Inverted)
    }

    /// Scalar multiplier (`1.0` or `-1.0`).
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

/// Quantization scale for `TuringMachine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TuringScale {
    /// Unquantized chromatic scale.
    #[default]
    Chromatic,
    /// Major scale.
    Major,
    /// Natural minor scale.
    Minor,
    /// Five-note pentatonic scale.
    Pentatonic,
}

impl TuringScale {
    /// All supported Turing quantization scales.
    pub const ALL: [Self; 4] = [Self::Chromatic, Self::Major, Self::Minor, Self::Pentatonic];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Chromatic => "chromatic",
            Self::Major => "major",
            Self::Minor => "minor",
            Self::Pentatonic => "pentatonic",
        }
    }
}

/// Grain window envelope shape for `GranularOsc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GrainWindow {
    /// Raised-cosine Hann window.
    #[default]
    Hann,
    /// Bell-shaped Gaussian window.
    Gaussian,
    /// Flat-top trapezoid window.
    Trapezoid,
}

impl GrainWindow {
    /// All supported grain windows.
    pub const ALL: [Self; 3] = [Self::Hann, Self::Gaussian, Self::Trapezoid];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Hann => "hann",
            Self::Gaussian => "gaussian",
            Self::Trapezoid => "trapezoid",
        }
    }
}

/// Source waveform table for `GranularOsc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GrainSource {
    /// Sawtooth table.
    #[default]
    Saw,
    /// Sine table.
    Sine,
    /// Square table.
    Square,
    /// Triangle table.
    Triangle,
    /// Noise table.
    Noise,
}

impl GrainSource {
    /// All supported grain sources.
    pub const ALL: [Self; 5] = [
        Self::Saw,
        Self::Sine,
        Self::Square,
        Self::Triangle,
        Self::Noise,
    ];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Saw => "saw",
            Self::Sine => "sine",
            Self::Square => "square",
            Self::Triangle => "triangle",
            Self::Noise => "noise",
        }
    }
}

/// Number of steps in the SID per-frame waveform-mask sequence.
pub const SID_SEQ_STEPS: usize = 16;

/// Maximum raw 16-bit SID frequency register value.
pub const SID_FREQ_REG_MAX: u32 = 0xFFFF;

/// Maximum raw 12-bit SID pulse-width register value.
pub const SID_PW_REG_MAX: u32 = 0xFFF;

macro_rules! sid_register {
    ($Ty:ident, $raw:ty, $get:ident, $min:literal, $max:literal, $default:literal) => {
        /// Validated SID register value.
        #[must_use]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $Ty($raw);

        impl $Ty {
            /// Power-on default value.
            pub const DEFAULT: Self = Self($default);

            /// Raw register value.
            #[inline]
            #[must_use]
            pub const fn $get(self) -> $raw {
                self.0
            }
        }

        impl Default for $Ty {
            fn default() -> Self {
                Self::DEFAULT
            }
        }

        impl TryFrom<$raw> for $Ty {
            type Error = SidRegisterRange;

            fn try_from(value: $raw) -> Result<Self, Self::Error> {
                if ($min..=$max).contains(&value) {
                    Ok(Self(value))
                } else {
                    Err(SidRegisterRange)
                }
            }
        }

        impl From<$Ty> for $raw {
            fn from(value: $Ty) -> Self {
                value.0
            }
        }
    };
}

sid_register!(SidFrequencyRegister, u32, as_u32, 0, 65535, 0);
sid_register!(SidPulseWidthRegister, u32, as_u32, 0, 4095, 2048);
impl SidPulseWidthRegister {
    /// The register as a part of its largest value.
    #[inline]
    pub(crate) fn as_normalized(self) -> NormalizedValue {
        NormalizedValue::saturating(self.0 as f32 / SID_PW_REG_MAX as f32)
    }

    /// The nearest register step.
    #[inline]
    pub(crate) fn from_normalized(value: NormalizedValue) -> Self {
        Self((value.as_f32() * SID_PW_REG_MAX as f32).round() as u32)
    }
}
sid_register!(SidSequenceLength, u8, as_u8, 0, 16, 0);
sid_register!(SidSequenceRate, u8, as_u8, 1, 16, 1);
sid_register!(SidWaveformMask, u8, as_u8, 0, 15, 0);
sid_register!(SidFrequencyMask, u32, as_u32, 0, 65535, 0);

/// Valid non-zero 23-bit initial state of the SID noise LFSR (`1..=0x7F_FFFF`).
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SidNoiseSeed(u32);

impl SidNoiseSeed {
    /// Minimum non-zero LFSR seed (`1`).
    pub const MIN: u32 = 1;
    /// Maximum 23-bit LFSR seed (`0x7F_FFFF`).
    pub const MAX: u32 = 0x7F_FFFF;
    /// Default all-ones 23-bit seed (`0x7F_FFFF`).
    pub const DEFAULT: Self = Self(Self::MAX);

    /// Construct a validated non-zero 23-bit LFSR seed, refusing `0` or values `> MAX`.
    #[inline]
    pub const fn new(value: u32) -> Result<Self, SidRegisterRange> {
        if value >= Self::MIN && value <= Self::MAX {
            Ok(Self(value))
        } else {
            Err(SidRegisterRange)
        }
    }

    /// Raw 23-bit seed value.
    #[inline]
    #[must_use]
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}

impl Default for SidNoiseSeed {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TryFrom<u32> for SidNoiseSeed {
    type Error = SidRegisterRange;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// SID chip model selecting combined-waveform and DAC behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SidModel {
    /// MOS 6581 (non-linear DAC and bus pulldown).
    #[default]
    Mos6581,
    /// MOS 8580 (near-linear DAC).
    Mos8580,
}

impl SidModel {
    /// All supported SID chip models.
    pub const ALL: [Self; 2] = [Self::Mos6581, Self::Mos8580];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Mos6581 => "6581",
            Self::Mos8580 => "8580",
        }
    }
}

/// SID master clock standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SidClock {
    /// PAL C64 clock (985,248 Hz, 50 Hz frames).
    #[default]
    Pal,
    /// NTSC C64 clock (1,022,727 Hz, 60 Hz frames).
    Ntsc,
}

impl SidClock {
    /// All supported clock standards.
    pub const ALL: [Self; 2] = [Self::Pal, Self::Ntsc];

    /// Master chip clock frequency in Hz.
    #[inline]
    #[must_use]
    pub const fn clock_hz(self) -> f64 {
        match self {
            Self::Pal => 985_248.0,
            Self::Ntsc => 1_022_727.0,
        }
    }

    /// Driver sequence frame rate in Hz.
    #[inline]
    #[must_use]
    pub const fn frame_rate_hz(self) -> f32 {
        match self {
            Self::Pal => 50.0,
            Self::Ntsc => 60.0,
        }
    }

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Pal => "pal",
            Self::Ntsc => "ntsc",
        }
    }
}

/// SID clock-domain conversion quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SidQuality {
    /// Hybrid PolyBLEP / auto-oversampling path.
    #[default]
    Fast,
    /// Always 4x oversampled with half-band decimation.
    High,
}

impl SidQuality {
    /// All supported quality modes.
    pub const ALL: [Self; 2] = [Self::Fast, Self::High];

    /// Stable machine identifier matching authored choice keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::High => "high",
        }
    }
}

/// Maximum number of intra-voice unison oscillators supported by `Oscillator`.
pub const MAX_OSCILLATOR_UNISON: u8 = 7;

/// Validated intra-voice unison voice count for `Oscillator` (`1..=7`).
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OscillatorUnisonCount(u8);

impl OscillatorUnisonCount {
    /// Single-voice oscillator (unison disabled).
    pub const ONE: Self = Self(1);
    /// Maximum supported unison voice count.
    pub const MAX: Self = Self(MAX_OSCILLATOR_UNISON);

    /// Construct a validated unison voice count in `1..=7`.
    pub fn new(count: u8) -> Result<Self, OscillatorUnisonError> {
        if (1..=MAX_OSCILLATOR_UNISON).contains(&count) {
            Ok(Self(count))
        } else {
            Err(OscillatorUnisonError {
                value: u32::from(count),
            })
        }
    }

    /// Raw voice count as `u8`.
    #[inline]
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self.0
    }

    /// Raw voice count as `usize`.
    #[inline]
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

impl Default for OscillatorUnisonCount {
    fn default() -> Self {
        Self::ONE
    }
}

impl TryFrom<u32> for OscillatorUnisonCount {
    type Error = OscillatorUnisonError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        u8::try_from(value)
            .ok()
            .and_then(|count| Self::new(count).ok())
            .ok_or(OscillatorUnisonError { value })
    }
}

/// Native `Oscillator` waveform shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OscillatorWaveform {
    /// Pure sine wave.
    #[default]
    Sine,
    /// Triangle wave (PolyBLAMP corner-corrected at phase `0` and `0.5` unless `Raw`).
    Triangle,
    /// Sawtooth wave.
    Sawtooth,
    /// 50% square wave.
    Square,
    /// Variable-width pulse wave.
    Pulse,
    /// Closed-form O(1) Discrete Summation Formula (DSF) band-limited sawtooth.
    DsfSaw,
}

impl OscillatorWaveform {
    /// All supported oscillator waveforms.
    pub const ALL: [Self; 6] = [
        Self::Sine,
        Self::Triangle,
        Self::Sawtooth,
        Self::Square,
        Self::Pulse,
        Self::DsfSaw,
    ];
}

/// Native `Oscillator` FM scaling mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OscillatorFmMode {
    /// Exponential FM via `dsp_math::apply_fm_hz` (`freq * 2^(cv.clamp(-1, 1) * 2)`,
    /// clamped to `[0.01, 100_000]` Hz).
    #[default]
    Exponential,
    /// Linear FM (`(freq + fm * freq * 4).clamp(1.0, 100_000.0)`).
    Linear,
}

impl OscillatorFmMode {
    /// All supported FM modes.
    pub const ALL: [Self; 2] = [Self::Exponential, Self::Linear];
}

/// Native `Oscillator` anti-aliasing algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OscillatorAntiAlias {
    /// Polynomial Band-Limited Step (PolyBLEP / PolyBLAMP).
    #[default]
    PolyBlep,
    /// Minimum-phase windowed-sinc band-limited step table.
    MinBlep,
    /// Uncorrected naive waveform.
    Raw,
}

impl OscillatorAntiAlias {
    /// All supported anti-aliasing modes.
    pub const ALL: [Self; 3] = [Self::PolyBlep, Self::MinBlep, Self::Raw];
}

/// Native `MultimodeFilter` response mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FilterMode {
    /// Passes frequencies below cutoff.
    #[default]
    Lowpass,
    /// Passes frequencies above cutoff.
    Highpass,
    /// Passes frequencies around cutoff.
    Bandpass,
    /// Attenuates frequencies around cutoff.
    Notch,
    /// Resonant all-pass/peak response (`LP - HP`).
    Peak,
    /// Low-frequency shelf (`0.5 * input + 0.5 * LP`).
    LowShelf,
    /// High-frequency shelf (`0.5 * input + 0.5 * HP`).
    HighShelf,
}

impl FilterMode {
    /// All supported filter response modes.
    pub const ALL: [Self; 7] = [
        Self::Lowpass,
        Self::Highpass,
        Self::Bandpass,
        Self::Notch,
        Self::Peak,
        Self::LowShelf,
        Self::HighShelf,
    ];
}

/// Native `MultimodeFilter` character topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FilterModel {
    /// Clean 2-pole ZDF TPT state-variable filter with optional pre-drive saturation.
    #[default]
    Standard,
    /// Morphing ZDF TPT SVF with normalized `tanh` pre-saturation and constant-power
    /// `LP -> BP -> HP -> Notch` crossfade driven by `morph`.
    Fluid,
    /// Aggressive 4-pole TPT cascade with asymmetric diode-clipped feedback.
    Screamer,
    /// 2-pole ZDF resonant filter with resonance-dependent `tanh`-to-sine-fold feedback.
    Acid,
    /// 4-pole constant-Q fast ladder with smooth pre-drive and bounded feedback.
    Karlsen,
}

impl FilterModel {
    /// All supported filter character models.
    pub const ALL: [Self; 5] = [
        Self::Standard,
        Self::Fluid,
        Self::Screamer,
        Self::Acid,
        Self::Karlsen,
    ];
}
