//! Immutable authored settings and executable choice types for stereo inserts.
//! The compiler validates effect-specific ranges.

use crate::dsp::NoiseState;
use crate::quantities::UnitError;

pub use perty_core::effects::{
    DelayMode, DistortionMode, FftSizeOption, ImpulseResponse, ReverseGateMode, ReverseGateTrigger,
    WaveshaperCurve,
};

/// Bounded count of parallel voices or resonator modes inside an insert node.
///
/// Each insert validates its own exact bounds during node preparation.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeVoiceCount(u8);

impl NodeVoiceCount {
    /// Dual-voice preset (`2`).
    pub const DUAL: Self = Self(2);

    /// Construct a node voice or mode count.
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
}

/// Convolver impulse-response decay trim in `[0.1, 1.0]`.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct ConvolverDecay(f32);

impl ConvolverDecay {
    /// Minimum decay trim (`0.1`).
    pub const MIN: Self = Self(0.1);
    /// Maximum decay trim (`1.0`).
    pub const MAX: Self = Self(1.0);
    /// Full unshortened tail (`1.0`).
    pub const FULL: Self = Self(1.0);

    /// Construct a validated decay trim, refusing non-finite values and values outside `0.1..=1.0`.
    #[inline]
    pub fn new(value: f32) -> Result<Self, UnitError> {
        if !value.is_finite() {
            return Err(UnitError::NotFinite {
                unit: "ConvolverDecay",
                value,
            });
        }
        if !(Self::MIN.0..=Self::MAX.0).contains(&value) {
            return Err(UnitError::OutsideRange {
                unit: "ConvolverDecay",
                value,
                min: Self::MIN.0,
                max: Self::MAX.0,
            });
        }
        Ok(Self(value))
    }

    /// Raw decay multiplier.
    #[inline]
    #[must_use]
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}

impl Default for ConvolverDecay {
    fn default() -> Self {
        Self::FULL
    }
}

/// Authored Waveshaper insert settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaveshaperSettings {
    /// Shaping curve.
    pub curve: WaveshaperCurve,
    /// Drive amount.
    pub drive: crate::quantities::NormalizedValue,
    /// DC offset before shaping.
    pub bias: crate::controller::BipolarValue,
    /// Curve asymmetry.
    pub symmetry: crate::controller::BipolarValue,
    /// Wet proportion.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored Phaser insert settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaserSettings {
    /// Modulator frequency.
    pub rate: crate::quantities::Hertz,
    /// Modulation depth.
    pub depth: crate::quantities::NormalizedValue,
    /// Feedback proportion.
    pub feedback: crate::controller::BipolarValue,
    /// Sweep center frequency.
    pub center_freq: crate::quantities::Hertz,
    /// Wet proportion.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored Univibe insert settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnivibeSettings {
    /// Modulator frequency.
    pub rate: crate::quantities::Hertz,
    /// Modulation depth.
    pub depth: crate::quantities::NormalizedValue,
    /// Feedback proportion.
    pub feedback: crate::quantities::NormalizedValue,
    /// Wet proportion.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored Flanger insert settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlangerSettings {
    /// Modulator frequency.
    pub rate: crate::quantities::Hertz,
    /// Modulation depth.
    pub depth: crate::quantities::NormalizedValue,
    /// Feedback proportion.
    pub feedback: crate::controller::BipolarValue,
    /// Base delay in milliseconds.
    pub delay: crate::quantities::Milliseconds,
    /// Wet proportion.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored EnsembleChorus insert settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnsembleChorusSettings {
    /// Modulator frequency.
    pub rate: crate::quantities::Hertz,
    /// Modulation depth.
    pub depth: crate::quantities::Milliseconds,
    /// Base delay in milliseconds.
    pub base_delay: crate::quantities::Milliseconds,
    /// Wet proportion.
    pub mix: crate::quantities::NormalizedValue,
    /// Tone filter control.
    pub tone: crate::quantities::NormalizedValue,
    /// BBD noise amount.
    pub noise: crate::quantities::NormalizedValue,
    /// Stereo field width.
    pub stereo_width: crate::quantities::NormalizedValue,
    /// Active chorus voices.
    pub voices: NodeVoiceCount,
}

/// Authored TransientShaper settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransientShaperSettings {
    /// Attack control.
    pub attack: crate::quantities::Decibels,
    /// Sustain control.
    pub sustain: crate::quantities::Decibels,
    /// Sensitivity control.
    pub sensitivity: crate::quantities::NormalizedValue,
    /// Window control.
    pub window: crate::quantities::Milliseconds,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored CrossoverSplitter settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossoverSplitterSettings {
    /// Hertz control.
    pub frequency: crate::quantities::Hertz,
    /// Low gain control.
    pub low_gain: crate::quantities::NormalizedValue,
    /// High gain control.
    pub high_gain: crate::quantities::NormalizedValue,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored FrequencyShifter settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrequencyShifterSettings {
    /// Shift control.
    pub shift: crate::quantities::FrequencyOffset,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
    /// Mode control.
    pub mode: crate::quantities::NormalizedValue,
}

/// Authored ModalResonator settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModalResonatorSettings {
    /// Base note control.
    pub base_note: crate::quantities::MidiNote,
    /// Spread control.
    pub spread: crate::quantities::NormalizedValue,
    /// Modes control.
    pub modes: NodeVoiceCount,
    /// Decay control.
    pub decay: crate::quantities::NormalizedValue,
    /// Brightness control.
    pub brightness: crate::quantities::NormalizedValue,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored BbdDelay settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BbdDelaySettings {
    /// Time control.
    pub time: crate::quantities::Seconds,
    /// Feedback control.
    pub feedback: crate::quantities::NormalizedValue,
    /// Tone control.
    pub tone: crate::quantities::NormalizedValue,
    /// Wow flutter control.
    pub wow_flutter: crate::quantities::NormalizedValue,
    /// Clock noise control.
    pub clock_noise: crate::quantities::NormalizedValue,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored stereo reverb settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverbSettings {
    /// Room size control.
    pub room_size: crate::quantities::NormalizedValue,
    /// Pre delay control.
    pub pre_delay: crate::quantities::Seconds,
    /// Damping control.
    pub damping: crate::quantities::NormalizedValue,
    /// Width control.
    pub width: crate::quantities::NormalizedValue,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
    /// Decay control.
    pub decay: crate::quantities::NormalizedValue,
    /// Diffusion control.
    pub diffusion: crate::quantities::NormalizedValue,
    /// Low cut control.
    pub low_cut: crate::quantities::Hertz,
}

/// The settings of a compressor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressorSettings {
    /// The level where it begins.
    pub threshold: crate::quantities::Decibels,
    /// How much of what is above it goes away.
    pub ratio: crate::quantities::Ratio,
    /// The time to close.
    pub attack: crate::quantities::Milliseconds,
    /// The time to open.
    pub release: crate::quantities::Milliseconds,
    /// The gain after it.
    pub makeup: crate::quantities::Decibels,
    /// The compressed part of the output.
    pub mix: crate::quantities::NormalizedValue,
    /// Listen to the second input where it has a cable.
    pub sidechain_enabled: bool,
    /// The low cut of the second input.
    pub sidechain_filter: crate::quantities::Hertz,
}

impl Default for CompressorSettings {
    fn default() -> Self {
        use crate::quantities::{Decibels, Hertz, Milliseconds, NormalizedValue, Ratio};
        Self {
            threshold: Decibels::new(-20.0).unwrap_or(Decibels::ZERO),
            ratio: Ratio::new(4.0).unwrap_or(Ratio::UNITY),
            attack: Milliseconds::new(10.0).unwrap_or(Milliseconds::ZERO),
            release: Milliseconds::new(100.0).unwrap_or(Milliseconds::ZERO),
            makeup: Decibels::ZERO,
            mix: NormalizedValue::FULL,
            sidechain_enabled: false,
            sidechain_filter: Hertz::new(80.0).unwrap_or(Hertz::ZERO),
        }
    }
}

/// The settings of a stereo tilt equalizer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TiltEqSettings {
    /// Negative darkens and positive brightens the input.
    pub tilt: crate::controller::BipolarValue,
    /// Where the split is.
    pub center_freq: crate::quantities::Hertz,
    /// The tilted part of the output.
    pub mix: crate::quantities::NormalizedValue,
}

/// The settings of a mid/side stage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidSideSettings {
    /// One half is the width of the input.
    pub width: crate::quantities::NormalizedValue,
    /// The level of the middle.
    pub mid_gain: crate::quantities::Decibels,
    /// The level of the sides.
    pub side_gain: crate::quantities::Decibels,
    /// A signed part of a half turn.
    pub rotation: crate::controller::BipolarValue,
    /// The processed part of the output.
    pub mix: crate::quantities::NormalizedValue,
}

/// What every source can move in a distortion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DistortionSettings {
    /// How hard the curve is driven.
    pub drive: crate::quantities::NormalizedValue,
    /// How much of the top is left.
    pub tone: crate::quantities::NormalizedValue,
    /// The distorted part of the output.
    pub mix: crate::quantities::NormalizedValue,
    /// The steps of the bit crusher.
    pub bit_depth: crate::quantities::BitDepth,
}

impl Default for DistortionSettings {
    fn default() -> Self {
        use crate::quantities::{BitDepth, NormalizedValue};
        Self {
            drive: NormalizedValue::ZERO,
            tone: NormalizedValue::FULL,
            mix: NormalizedValue::FULL,
            bit_depth: BitDepth::DEFAULT,
        }
    }
}

/// The settings of a stereo delay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DelaySettings {
    /// The time of the left side, without tempo sync.
    pub time_left: crate::quantities::Seconds,
    /// The time of the right side, without tempo sync.
    pub time_right: crate::quantities::Seconds,
    /// What returns to the lines.
    pub feedback: crate::quantities::NormalizedValue,
    /// The delayed part of the output.
    pub mix: crate::quantities::NormalizedValue,
    /// How much of the top each return keeps.
    pub high_cut_position: crate::quantities::NormalizedValue,
}

/// One short repeat that is not mixed in.
impl Default for DelaySettings {
    fn default() -> Self {
        use crate::quantities::{NormalizedValue, Seconds};
        Self {
            time_left: Seconds::MILLISECOND,
            time_right: Seconds::MILLISECOND,
            feedback: NormalizedValue::ZERO,
            mix: NormalizedValue::ZERO,
            high_cut_position: NormalizedValue::FULL,
        }
    }
}

/// The settings of a low-frequency oscillator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LfoSettings {
    /// The rate without tempo sync.
    pub rate: crate::quantities::Hertz,
    /// The peak of the shape.
    pub depth: crate::quantities::NormalizedValue,
    /// Where in the period it starts.
    pub phase: crate::quantities::NormalizedValue,
}

/// Authored stereo chorus settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChorusSettings {
    /// Rate control.
    pub rate: crate::quantities::Hertz,
    /// Depth control.
    pub depth: crate::quantities::NormalizedValue,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
    /// Voices control.
    pub voices: NodeVoiceCount,
}

/// Authored stereo eq settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqSettings {
    /// Low frequency control.
    pub low_frequency: crate::quantities::Hertz,
    /// Low gain control.
    pub low_gain: crate::quantities::Decibels,
    /// Mid frequency control.
    pub mid_frequency: crate::quantities::Hertz,
    /// Mid gain control.
    pub mid_gain: crate::quantities::Decibels,
    /// Mid q control.
    pub mid_q: crate::quantities::Resonance,
    /// High frequency control.
    pub high_frequency: crate::quantities::Hertz,
    /// High gain control.
    pub high_gain: crate::quantities::Decibels,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// What the three bands of an equalizer multiply with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqSections {
    /// `b0`, `b1` and `a1` of the low shelf.
    pub(crate) low: [f64; 3],
    /// `a1`, `a2`, `a3` and the amount of the band in the peak, a state variable filter.
    pub(crate) mid: [f64; 4],
    /// As `low`.
    pub(crate) high: [f64; 3],
}

/// Authored stereo limiter settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimiterSettings {
    /// Ceiling control.
    pub ceiling: crate::quantities::Decibels,
    /// Look ahead control.
    pub look_ahead: crate::quantities::Milliseconds,
    /// Release control.
    pub release: crate::quantities::Milliseconds,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored ReverseGateReverb settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverseGateReverbSettings {
    /// Window control.
    pub window: crate::quantities::Milliseconds,
    /// Mode control.
    pub mode: ReverseGateMode,
    /// Trigger control.
    pub trigger: ReverseGateTrigger,
    /// Threshold control.
    pub threshold: crate::quantities::Decibels,
    /// Gate time control.
    pub gate_time: crate::quantities::Milliseconds,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored GranularFx settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GranularFxSettings {
    /// Buffer control.
    pub buffer: crate::quantities::Seconds,
    /// Grain size control.
    pub grain_size: crate::quantities::Milliseconds,
    /// Density control.
    pub density: crate::quantities::NormalizedValue,
    /// Position control.
    pub position: crate::quantities::NormalizedValue,
    /// Pos spread control.
    pub pos_spread: crate::quantities::NormalizedValue,
    /// Pitch spread control.
    pub pitch_spread: crate::quantities::NormalizedValue,
    /// Pan spread control.
    pub pan_spread: crate::quantities::NormalizedValue,
    /// Freeze control.
    pub freeze: bool,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

impl GranularFxSettings {
    /// Draw the V1 grain speed from a uniform pitch offset spanning up to one octave.
    pub(crate) fn next_grain_speed(&self, noise: &mut NoiseState) -> f32 {
        let octave_offset = noise.next_bipolar() * self.pitch_spread.as_f32();
        2.0_f32.powf(octave_offset)
    }
}

/// Authored ShimmerReverb settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShimmerReverbSettings {
    /// Room size control.
    pub room_size: crate::quantities::NormalizedValue,
    /// Decay control.
    pub decay: crate::quantities::NormalizedValue,
    /// Damping control.
    pub damping: crate::quantities::NormalizedValue,
    /// Pre delay control.
    pub pre_delay: crate::quantities::Seconds,
    /// Pitch control.
    pub pitch: crate::quantities::Semitones,
    /// Shimmer control.
    pub shimmer: crate::quantities::NormalizedValue,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored Vocoder settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VocoderSettings {
    /// Order control.
    pub order: crate::quantities::NormalizedValue,
    /// Window size control.
    pub window_size: crate::quantities::Milliseconds,
    /// Mix control.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored PhaseVocoder settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaseVocoderSettings {
    /// Fft size.
    pub fft_size: FftSizeOption,
    /// Mix.
    pub mix: crate::quantities::NormalizedValue,
    /// Freeze.
    pub freeze: bool,
    /// Pitch shift.
    pub pitch_shift: crate::quantities::Semitones,
}

/// Authored SpectralBlur settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpectralBlurSettings {
    /// Fft size.
    pub fft_size: FftSizeOption,
    /// Mix.
    pub mix: crate::quantities::NormalizedValue,
    /// Freeze.
    pub freeze: bool,
    /// Blur time.
    pub blur_time: crate::quantities::NormalizedValue,
    /// Blur freq.
    pub blur_freq: crate::quantities::NormalizedValue,
}

/// Authored partitioned convolution controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConvolverSettings {
    /// Ir type.
    pub ir_type: ImpulseResponse,
    /// Mix.
    pub mix: crate::quantities::NormalizedValue,
    /// Pre delay.
    pub pre_delay: crate::quantities::Milliseconds,
    /// Decay.
    pub decay: ConvolverDecay,
    /// Brightness.
    pub brightness: crate::quantities::NormalizedValue,
    /// Dynamic.
    pub dynamic: crate::quantities::NormalizedValue,
}
