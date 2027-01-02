//! Authored controls and fixed-size DSP for native voice nodes.

mod euclidean;
pub(crate) mod glide;
mod types;
pub use crate::diagnostics::{EnvelopeTimeScaleError, InvalidMsegSlot, OscillatorUnisonError};
pub(crate) use euclidean::euclidean_pattern;
pub use glide::{PitchGlideState, PreparedPitchGlide};
pub use perty_core::{
    filter::{FilterMode, FilterModel},
    modulation::{EasingCurve, KineticLoopMode, Polarity, TuringScale},
    oscillator::{
        AntiAliasMode, ChaoticSystem, FmAlgorithm, FmMode, FmWaveform, GrainSource, GrainWindow,
        LaAttackType, MathAlgo, MechanicalNoiseType, NoiseType, SubOscOctave, SubOscWaveform,
        Waveform, WavetableSelect,
    },
    sampler::PlayDirection,
    sid::{
        SidClock, SidFrequencyMask, SidFrequencyRegister, SidModel, SidPulseWidthRegister,
        SidQuality, SidSeed, SidSequenceLength, SidSequenceRate, SidWaveformMask,
    },
};
pub use types::{MAX_OSCILLATOR_UNISON, OscillatorUnisonCount, SID_SEQ_STEPS, StepCount};

/// Authored BodyResonance settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyResonanceSettings {
    /// Freq.
    pub freq: crate::quantities::Hertz,
    /// Resonance.
    pub resonance: crate::quantities::NormalizedValue,
    /// Size.
    pub size: crate::quantities::NormalizedValue,
    /// Bright.
    pub bright: crate::quantities::NormalizedValue,
    /// Mix.
    pub mix: crate::quantities::NormalizedValue,
}

/// Authored LadderFilter settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LadderFilterSettings {
    /// Cutoff.
    pub cutoff: crate::quantities::Hertz,
    /// Resonance.
    pub resonance: crate::quantities::NormalizedValue,
    /// Drive.
    pub drive: crate::quantities::Gain,
}

/// Trapezoidal integrator memory of each of the three body resonances.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BodyResonanceState(pub(crate) [[crate::dsp::FilterState; 2]; 3]);

/// Trapezoidal integrator memory of the four ladder stages.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LadderFilterState(pub(crate) [crate::dsp::FilterState; 4]);

/// V1's cutoff input spans four octaves per unit before the filter's frequency limit.
pub(crate) fn ladder_cutoff(base: crate::quantities::Hertz, cv: f32) -> crate::quantities::Hertz {
    let clamped = (base.as_f32() * (cv * 4.0).exp2()).clamp(20.0, 20000.0);
    crate::quantities::Hertz::new(clamped).unwrap_or(crate::quantities::Hertz::ZERO)
}

/// Authored FormantFilter settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FormantFilterSettings {
    /// Vowel.
    pub vowel: crate::quantities::NormalizedValue,
    /// Cutoff.
    pub cutoff: crate::quantities::Hertz,
    /// Resonance.
    pub resonance: crate::quantities::NormalizedValue,
    /// Mix.
    pub mix: crate::quantities::NormalizedValue,
}

/// Deterministic DSP seed derived from the authored node identity before execution slots are assigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct VoiceNoiseSeed(u32);

impl VoiceNoiseSeed {
    /// Preserve the authored 32-bit seed.
    pub const fn new(seed: u32) -> Self {
        Self(seed)
    }
    /// Fold both halves of a project-local identity into the generator's 32-bit state.
    pub const fn from_identity(identity: u64) -> Self {
        let [a, b, c, d, e, f, g, h] = u64::to_le_bytes(identity);
        Self(
            u32::from_le_bytes([a, b, c, d])
                ^ u32::from_le_bytes([e, f, g, h]).wrapping_mul(0x9E37_79B1),
        )
    }
    /// Seed before applying the local voice offset.
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}

/// Authored DriftGenerator settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriftGeneratorSettings {
    /// Seed from the stable authored identity.
    pub seed: VoiceNoiseSeed,
    /// Rate.
    pub rate: crate::quantities::Hertz,
    /// Depth.
    pub depth: crate::quantities::NormalizedValue,
    /// Smoothness.
    pub smoothness: crate::quantities::NormalizedValue,
}

/// Two input and two output delays for each formant band.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FormantFilterState(pub(crate) [[f32; 4]; 3]);

/// Per-voice random walk, oscillator phase and smoothing history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriftGeneratorState {
    pub(crate) seed: u32,
    pub(crate) current: f32,
    pub(crate) target: f32,
    pub(crate) phase: f64,
    pub(crate) random: u32,
}
impl Default for DriftGeneratorState {
    fn default() -> Self {
        Self {
            seed: 0x9E37_79B9,
            current: 0.0,
            target: 0.0,
            phase: 0.0,
            random: 0x9E37_79B9,
        }
    }
}

pub(crate) fn vowel_bands(vowel: f32) -> [[f32; 3]; 3] {
    use types::formant::{FORMANT_BW, FORMANT_FREQ, FORMANT_GAIN};
    let pos = vowel.clamp(0.0, 1.0) * 4.0;
    let index = (pos as usize).min(3);
    let fraction = pos - index as f32;
    let mut result = [[0.0; 3]; 3];
    for band in 0..3 {
        result[band] = [&FORMANT_FREQ, &FORMANT_BW, &FORMANT_GAIN]
            .map(|table| table[index][band] * (1.0 - fraction) + table[index + 1][band] * fraction);
    }
    result
}

/// Authored SubOscillator settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubOscillatorSettings {
    /// Waveform.
    pub waveform: SubOscWaveform,
    /// Octave.
    pub octave: SubOscOctave,
    /// Level.
    pub level: crate::quantities::Gain,
    /// Glide time.
    pub glide_time: crate::quantities::Seconds,
}

/// Authored AdditiveOsc settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdditiveOscSettings {
    /// Tilt.
    pub tilt: crate::quantities::NormalizedValue,
    /// Odd even.
    pub odd_even: crate::quantities::NormalizedValue,
    /// Brightness.
    pub brightness: crate::quantities::NormalizedValue,
    /// Stretch.
    pub stretch: crate::quantities::NormalizedValue,
    /// Randomize.
    pub randomize: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
    /// Glide time.
    pub glide_time: crate::quantities::Seconds,
}

/// Authored AmFormant settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmFormantSettings {
    /// Vowel.
    pub vowel: crate::quantities::NormalizedValue,
    /// Carrier ratio.
    pub carrier_ratio: crate::quantities::Ratio,
    /// Depth.
    pub depth: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
}

/// Authored RingMod settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RingModSettings {
    /// Carrier freq.
    pub carrier_freq: crate::quantities::Hertz,
    /// Carrier wave.
    pub carrier_wave: Waveform,
    /// Mix.
    pub mix: crate::quantities::NormalizedValue,
    /// Freq ratio.
    pub freq_ratio: crate::quantities::Ratio,
    /// Key track.
    pub key_track: crate::quantities::NormalizedValue,
}

/// Authored MechanicalNoise settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MechanicalNoiseSettings {
    /// Seed from the stable authored identity.
    pub seed: VoiceNoiseSeed,
    /// Noise type.
    pub noise_type: MechanicalNoiseType,
    /// Duration.
    pub duration: crate::quantities::Milliseconds,
    /// Cutoff.
    pub cutoff: crate::quantities::Hertz,
    /// Vel sens.
    pub vel_sens: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::Gain,
}

/// Authored EnvelopeFollower settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvelopeFollowerSettings {
    /// Attack.
    pub attack: crate::quantities::Milliseconds,
    /// Release.
    pub release: crate::quantities::Milliseconds,
    /// Sensitivity.
    pub sensitivity: crate::quantities::NormalizedValue,
}

/// Oscillator pitch and phase history for SubOscillator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubOscillatorState {
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) held: bool,
    pub(crate) phase: crate::dsp::Phase,
    pub(crate) phase_sub: f32,
}
impl Default for SubOscillatorState {
    fn default() -> Self {
        Self {
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
            held: false,
            phase: crate::dsp::Phase::ZERO,
            phase_sub: 0.0,
        }
    }
}

/// Oscillator pitch and phase history for AdditiveOsc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdditiveOscState {
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) held: bool,
}
impl Default for AdditiveOscState {
    fn default() -> Self {
        Self {
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
            held: false,
        }
    }
}

/// Oscillator pitch and phase history for AmFormant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmFormantState {
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) held: bool,
    pub(crate) phase: crate::dsp::Phase,
    pub(crate) phase_sub: f32,
    pub(crate) carriers: [crate::dsp::Phase; 3],
}
impl Default for AmFormantState {
    fn default() -> Self {
        Self {
            pitch: crate::quantities::Hertz::ZERO,
            glide: PitchGlideState::default(),
            held: false,
            phase: crate::dsp::Phase::ZERO,
            phase_sub: 0.0,
            carriers: [crate::dsp::Phase::ZERO; 3],
        }
    }
}

/// Oscillator pitch and phase history for RingMod.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RingModState {
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) held: bool,
    pub(crate) phase: crate::dsp::Phase,
    pub(crate) phase_sub: f32,
}
impl Default for RingModState {
    fn default() -> Self {
        Self {
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
            held: false,
            phase: crate::dsp::Phase::ZERO,
            phase_sub: 0.0,
        }
    }
}

/// Envelope follower amplitude history and note gate.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EnvelopeFollowerState {
    pub(crate) envelope: crate::dsp::FilterState,
    pub(crate) held: bool,
}
/// Burst envelope, edge detector and deterministic noise source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MechanicalNoiseState {
    pub(crate) seed: u32,
    pub(crate) length: usize,
    pub(crate) position: usize,
    pub(crate) filtered: crate::dsp::FilterState,
    pub(crate) velocity: crate::quantities::Velocity,
    pub(crate) strength: crate::quantities::NormalizedValue,
    pub(crate) held: bool,
    pub(crate) last_trigger: f32,
    pub(crate) random: crate::hash::RtRng,
}
impl Default for MechanicalNoiseState {
    fn default() -> Self {
        Self {
            seed: 0,
            length: 0,
            position: 0,
            filtered: crate::dsp::FilterState::ZERO,
            velocity: crate::quantities::Velocity::FULL,
            strength: crate::quantities::NormalizedValue::MIN,
            held: false,
            last_trigger: 0.0,
            random: crate::hash::RtRng::new(0x004D_4543_4801),
        }
    }
}

pub(crate) fn fast_sin_turns(turns: f32) -> f32 {
    // Wrap to [0, 1) — floor is a single instruction on x86 (vroundss)
    let phase = turns - turns.floor();
    // Map to [-0.5, 0.5] centered at zero crossing
    let x = if phase < 0.5 { phase } else { phase - 1.0 };
    // Parabolic approximation: exact at 0, ±0.25, ±0.5
    let y = 16.0 * x * (0.5 - x.abs());
    // Correction term: reduces max error from ~0.056 to ~0.001
    y * (0.225 * y.abs() + 0.775)
}

pub(crate) fn spectral_rolloff(harmonic_num: f32, tilt: f32) -> f32 {
    let octave = f32::log2(harmonic_num.max(1.0));
    (-tilt * octave * 3.0).exp()
}

pub(crate) fn odd_even_balance(harmonic_index: usize, balance: f32) -> f32 {
    let is_odd = (harmonic_index + 1) % 2 == 1;
    if is_odd {
        1.0 - balance * 0.8
    } else {
        balance * 1.2 + 0.2
    }
}

pub(crate) fn brightness_boost(harmonic_num: f32, brightness: f32) -> f32 {
    if harmonic_num > 4.0 {
        let boost = (brightness - 0.5) * 2.0;
        (1.0 + boost * (harmonic_num / 8.0).min(1.0)).max(0.0)
    } else {
        1.0
    }
}

pub(crate) fn triangle_wave(phase: f32) -> f32 {
    if phase < 0.5 {
        phase * 4.0 - 1.0
    } else {
        3.0 - phase * 4.0
    }
}

pub(crate) fn poly_blep(t: f32, dt: f32) -> f32 {
    let dt = dt.max(f32::EPSILON);
    if t < dt {
        // Rising edge at start of period
        let t = t / dt;
        2.0 * t - t * t - 1.0
    } else if t > 1.0 - dt {
        // Falling edge at end of period
        let t = (t - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

pub(crate) fn dsf_sawtooth(
    phase: crate::dsp::Phase,
    num_harmonics: u32,
    rolloff: crate::quantities::NormalizedValue,
) -> f32 {
    if num_harmonics == 0 {
        return 0.0;
    }
    let a = rolloff.as_f32().clamp(0.001, 0.999);
    let omega = phase.as_f32() * std::f32::consts::TAU;

    // Direct summation for small harmonic counts (RT-safe, bounded loop)
    let mut sum = 0.0_f32;
    let mut amp = 1.0_f32;
    let n = num_harmonics.min(64); // cap at 64 for RT safety
    for k in 1..=n {
        sum += amp * (k as f32 * omega).sin() / k as f32;
        amp *= a;
    }

    // Normalize to approximately [-1, 1]
    sum * (2.0 / std::f32::consts::PI)
}

pub(crate) fn mechanical_envelope(
    noise_type: MechanicalNoiseType,
    position: usize,
    length: usize,
) -> f32 {
    match noise_type {
        MechanicalNoiseType::KeyDown => {
            // Sharp attack, quick decay
            let progress = position as f32 / length as f32;
            let attack_end = 0.1;
            if progress < attack_end {
                progress / attack_end
            } else {
                (1.0 - (progress - attack_end) / (1.0 - attack_end)).powf(2.0)
            }
        }
        MechanicalNoiseType::KeyUp => {
            // Softer attack, longer decay
            let progress = position as f32 / length as f32;
            let attack_end = 0.2;
            if progress < attack_end {
                progress / attack_end
            } else {
                (1.0 - (progress - attack_end) / (1.0 - attack_end)).powf(1.5)
            }
        }
        MechanicalNoiseType::Pedal => {
            // Very short click
            let progress = position as f32 / length as f32;
            (1.0 - progress).powf(3.0)
        }
        MechanicalNoiseType::Hammer => {
            // Punchy attack
            let progress = position as f32 / length as f32;
            if progress < 0.05 {
                progress / 0.05
            } else {
                (1.0 - (progress - 0.05) / 0.95).powf(4.0)
            }
        }
    }
}

impl MechanicalNoiseState {
    pub(crate) fn for_seed(seed: u32) -> Self {
        Self {
            seed,
            random: crate::hash::RtRng::new(u64::from(seed) ^ 0x004D_4543_4801),
            ..Self::default()
        }
    }
}
impl DriftGeneratorState {
    pub(crate) fn for_seed(seed: u32) -> Self {
        let mut random = seed.wrapping_mul(0x9E37_79B1) ^ 0x85EB_CA6B;
        if random == 0 {
            random = 1;
        }
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        let r = (random as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let target = (r * std::f32::consts::FRAC_PI_2).sin();
        Self {
            seed,
            target,
            random,
            ..Self::default()
        }
    }
}

/// Authored KineticModulator controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KineticModulatorSettings {
    /// Duration.
    pub duration: crate::quantities::Seconds,
    /// Curve.
    pub curve: EasingCurve,
    /// Overshoot.
    pub overshoot: crate::quantities::NormalizedValue,
    /// Loop mode.
    pub loop_mode: KineticLoopMode,
    /// Bipolar.
    pub bipolar: bool,
    /// Retrigger.
    pub retrigger: bool,
}

/// Authored Fooglers controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FooglersSettings {
    /// Tap1.
    pub tap1: crate::quantities::NormalizedValue,
    /// Tap2.
    pub tap2: crate::quantities::NormalizedValue,
    /// Feedback.
    pub feedback: crate::quantities::NormalizedValue,
    /// Damping.
    pub damping: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
}

/// Authored LaSynth controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaSynthSettings {
    /// Attack type.
    pub attack_type: LaAttackType,
    /// Attack time.
    pub attack_time: crate::quantities::Milliseconds,
    /// Attack level.
    pub attack_level: crate::quantities::NormalizedValue,
    /// X fade time.
    pub x_fade_time: crate::quantities::Milliseconds,
    /// Brightness.
    pub brightness: crate::quantities::NormalizedValue,
}

/// Cursor and low-pass history of the Fooglers delay line.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FooglersState {
    pub(crate) taps: [crate::dsp::Glide; 2],
    pub(crate) write: usize,
    pub(crate) damping: f32,
}

/// Progress of the current easing sweep and previous trigger level.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct KineticModulatorState {
    pub(crate) phase: f32,
    pub(crate) backwards: bool,
    pub(crate) active: bool,
    pub(crate) last_trigger: f32,
}

/// Active linear-arithmetic attack and its noise and filter memories.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaSynthState {
    pub(crate) elapsed: Option<usize>,
    /// The lengths that the note started with.
    pub(crate) attack: usize,
    pub(crate) crossfade: usize,
    pub(crate) noise: crate::dsp::NoiseState,
    pub(crate) filter: f32,
}
impl Default for LaSynthState {
    fn default() -> Self {
        Self {
            elapsed: None,
            attack: 0,
            crossfade: 0,
            noise: crate::dsp::NoiseState::new(0x1234_5678),
            filter: 0.0,
        }
    }
}

pub(crate) fn kinetic_duration(base: f32, cv: f32) -> f32 {
    (base * (cv * 2.0).exp2()).max(0.001)
}
pub(crate) fn la_brightness_cutoff(brightness: crate::quantities::NormalizedValue) -> f32 {
    500.0 * 36.0_f32.powf(brightness.as_f32())
}

/// Authored PadSynth controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadSynthSettings {
    /// Bandwidth.
    pub bandwidth: crate::quantities::NormalizedValue,
    /// Tilt.
    pub tilt: crate::quantities::NormalizedValue,
    /// Detune.
    pub detune: crate::quantities::NormalizedValue,
    /// Base freq.
    pub base_freq: crate::quantities::Hertz,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
}

/// Playback cursor over an immutable, note-independent pad table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadSynthState {
    pub(crate) held: bool,
    pub(crate) phase: f64,
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) active: bool,
}
impl Default for PadSynthState {
    fn default() -> Self {
        Self {
            held: false,
            phase: 0.0,
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
            active: false,
        }
    }
}

/// Authored ChaoticOsc controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChaoticOscSettings {
    /// System.
    pub system: ChaoticSystem,
    /// Rate.
    pub rate: crate::quantities::Hertz,
    /// Chaos.
    pub chaos: crate::quantities::NormalizedValue,
    /// Depth.
    pub depth: crate::quantities::NormalizedValue,
}

/// Coordinates of one autonomous attractor and its reset input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChaoticOscState {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) z: f64,
    pub(crate) previous_reset: f32,
}
impl Default for ChaoticOscState {
    fn default() -> Self {
        Self {
            x: 3.0,
            y: 0.0,
            z: 0.1,
            previous_reset: 0.0,
        }
    }
}

/// Authored MathOscillator controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathOscillatorSettings {
    /// Algorithm.
    pub algorithm: MathAlgo,
    /// Hertz.
    pub frequency: crate::quantities::Hertz,
    /// Param a.
    pub param_a: crate::quantities::NormalizedValue,
    /// Param b.
    pub param_b: crate::quantities::NormalizedValue,
    /// Param c.
    pub param_c: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::Gain,
    /// Glide time.
    pub glide_time: crate::quantities::Seconds,
}

pub(crate) mod math_oscillator;
pub use math_oscillator::MathOscillatorState;

/// Authored BeatDetector controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatDetectorSettings {
    /// Sensitivity.
    pub sensitivity: crate::quantities::NormalizedValue,
    /// Filter freq.
    pub filter_freq: crate::quantities::Hertz,
    /// Hold time.
    pub hold_time: crate::quantities::Milliseconds,
}

/// Authored PitchTracker controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PitchTrackerSettings {
    /// Sensitivity.
    pub sensitivity: crate::quantities::NormalizedValue,
    /// Min freq.
    pub min_freq: crate::quantities::Hertz,
    /// Max freq.
    pub max_freq: crate::quantities::Hertz,
    /// Smoothing.
    pub smoothing: crate::quantities::NormalizedValue,
}

/// Envelope and gate state for an audio onset detector.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BeatDetectorState {
    pub(crate) envelope: f32,
    pub(crate) gate: f32,
    pub(crate) remaining: u32,
}
/// Autocorrelation analysis cursor and the held pitch estimate.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PitchTrackerState {
    pub(crate) cursor: usize,
    pub(crate) hop: usize,
    pub(crate) frequency: f32,
    pub(crate) smoothed: f32,
    pub(crate) gate: bool,
    pub(crate) filled: u16,
}

/// Authored KeyboardPanner controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyboardPannerSettings {
    /// Spread.
    pub spread: crate::quantities::NormalizedValue,
    /// Center.
    pub center: crate::quantities::MidiNote,
    /// Curve.
    pub curve: crate::controller::BipolarValue,
    /// Invert.
    pub invert: Polarity,
}

/// Authored FractalOsc controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FractalOscSettings {
    /// Roughness.
    pub roughness: crate::quantities::NormalizedValue,
    /// Spacing.
    pub spacing: crate::quantities::NormalizedValue,
    /// Dispersion.
    pub dispersion: crate::quantities::NormalizedValue,
    /// Spread.
    pub spread: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
    /// Glide time.
    pub glide_time: crate::quantities::Seconds,
}

/// What the keyboard panner keeps between keys.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KeyboardPannerState {
    /// The key that plays, or the centre before the first.
    pub(crate) key: Option<f32>,
    pub(crate) pan: crate::dsp::Glide,
}

/// The settings of a vector mixer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VectorMixerSettings {
    /// Horizontal position.
    pub x: crate::controller::BipolarValue,
    /// Vertical position.
    pub y: crate::controller::BipolarValue,
}

/// The settings of an audio input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioInputSettings {
    /// The level of the input.
    pub level: crate::quantities::Gain,
}

/// The partial phases live in the voice's prepared history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FractalOscState {
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
}
impl Default for FractalOscState {
    fn default() -> Self {
        Self {
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
        }
    }
}

/// Authored Euclidean controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EuclideanSettings {
    /// Tempo for the internal sixteenth-note clock.
    pub tempo: crate::tempo::Bpm,
    /// Steps.
    pub steps: StepCount,
    /// Pulses.
    pub pulses: StepCount,
    /// Rotation.
    pub rotation: StepCount,
    /// Swing.
    pub swing: crate::quantities::NormalizedValue,
}

/// Authored RandomGates controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RandomGatesSettings {
    /// Tempo for the internal sixteenth-note clock.
    pub tempo: crate::tempo::Bpm,
    /// Density.
    pub density: crate::quantities::NormalizedValue,
    /// Seed.
    pub seed: VoiceNoiseSeed,
    /// Burst.
    pub burst: crate::quantities::NormalizedValue,
    /// Gate len.
    pub gate_len: crate::quantities::NormalizedValue,
}

/// Authored TuringMachine controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TuringMachineSettings {
    /// Tempo for the internal sixteenth-note clock.
    pub tempo: crate::tempo::Bpm,
    /// Mutation.
    pub mutation: crate::quantities::NormalizedValue,
    /// Range.
    pub range: crate::quantities::NormalizedValue,
    /// Scale.
    pub scale: TuringScale,
    /// Length.
    pub length: StepCount,
}

/// Unipolar 1V/octave pitch CV over a two-octave `[0.0, 2.0]` span.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub(crate) struct PitchOctaves(f32);

impl PitchOctaves {
    pub(crate) const ZERO: Self = Self(0.0);

    #[inline]
    pub(crate) fn saturating(octaves: f32) -> Self {
        if octaves.is_finite() {
            Self(octaves.clamp(0.0, 2.0))
        } else {
            Self::ZERO
        }
    }

    #[inline]
    pub(crate) const fn as_f32(self) -> f32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EuclideanState {
    pub(crate) current_step: usize,
    pub(crate) next_step: usize,
    pub(crate) sample_counter: f64,
    pub(crate) gate_active: bool,
    pub(crate) previous: f32,
    pub(crate) external_elapsed: u32,
    pub(crate) external_period: u32,
    pub(crate) external_seen: bool,
    pub(crate) gate_high: bool,
    pub(crate) retrigger_delayed: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RandomGatesState {
    pub(crate) initial_seed: u32,
    pub(crate) step_counter: f64,
    pub(crate) gate_active: bool,
    pub(crate) gate_remaining: f32,
    pub(crate) burst_remaining: u8,
    pub(crate) cv_value: crate::quantities::NormalizedValue,
    pub(crate) previous: f32,
    pub(crate) rng_state: u32,
}
impl Default for RandomGatesState {
    fn default() -> Self {
        Self {
            initial_seed: 0,
            step_counter: 0.0,
            gate_active: false,
            gate_remaining: 0.0,
            burst_remaining: 0,
            cv_value: crate::quantities::NormalizedValue::MIN,
            previous: 0.0,
            rng_state: 0,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TuringMachineState {
    pub(crate) step_counter: f64,
    pub(crate) gate_active: bool,
    pub(crate) current_cv: PitchOctaves,
    pub(crate) previous: f32,
    pub(crate) external_elapsed: u32,
    pub(crate) external_period: u32,
    pub(crate) external_seen: bool,
    pub(crate) gate_high: bool,
    pub(crate) retrigger_delayed: bool,
    pub(crate) rng_state: u32,
    pub(crate) shift_register: u16,
}
impl Default for TuringMachineState {
    fn default() -> Self {
        Self {
            step_counter: 0.0,
            gate_active: false,
            current_cv: PitchOctaves::ZERO,
            previous: 0.0,
            external_elapsed: 0,
            external_period: 0,
            external_seen: false,
            gate_high: false,
            retrigger_delayed: false,
            rng_state: 12345,
            shift_register: 0xACE1,
        }
    }
}

/// Waveform or PCM sample source for [`GranularOscSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrainSourceKind {
    /// Synthesized 2-second 110 Hz periodic or noise grain table.
    Waveform(GrainSource),
    /// Loaded PCM sample grain source with explicit MIDI root key.
    Sample {
        /// Plan sample reference.
        sample: crate::sample::SampleRef,
        /// MIDI root key for pitch tracking (`0..=127`).
        root_key: crate::quantities::MidiNote,
    },
}

/// Maximum admitted PCM length for sample-backed granular synthesis (30 s at 192 kHz).
pub(crate) const MAX_GRANULAR_SAMPLE_FRAMES: usize = 192_000 * 30;

/// Authored GranularOsc controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GranularOscSettings {
    /// Grain size.
    pub grain_size: crate::quantities::Milliseconds,
    /// Density.
    pub density: crate::quantities::NormalizedValue,
    /// Position.
    pub position: crate::quantities::NormalizedValue,
    /// Pos spread.
    pub pos_spread: crate::quantities::NormalizedValue,
    /// Pitch spread.
    pub pitch_spread: crate::quantities::NormalizedValue,
    /// Pan spread.
    pub pan_spread: crate::quantities::NormalizedValue,
    /// Whether grains transpose with incoming MIDI pitch.
    pub pitch_tracking: bool,
    /// Playback direction of spawned grains.
    pub direction: crate::sample::PlayDirection,
    /// Independent playhead scan rate multiplier (`-4.0..=4.0`).
    pub scan_rate: crate::quantities::Gain,
    /// Freeze.
    pub freeze: bool,
    /// Window.
    pub window: GrainWindow,
    /// Waveform preset or loaded PCM sample source.
    pub source: GrainSourceKind,
    /// Level.
    pub level: crate::quantities::Gain,
    /// Glide time.
    pub glide_time: crate::quantities::Seconds,
}

/// Integer index, age, duration, pitch ratio, two constant-power gains, and
/// fractional sub-sample offset per grain.
pub(crate) const GRAIN_RECORD_SAMPLES: usize = 7;
pub(crate) const GRAIN_POOL_SAMPLES: usize = 32 * GRAIN_RECORD_SAMPLES;

/// Number of samples in the two-second source, capped at the V1 storage limit.
pub(crate) fn grain_table_samples(rate: f32) -> usize {
    ((rate * 2.0) as usize).min(96_000)
}
pub(crate) fn prepare_grain_table(
    source: GrainSource,
    rate: crate::quantities::SampleRate,
    buffer: &mut [f32],
) -> bool {
    let count = grain_table_samples(rate.as_f32());
    if count < 32 || buffer.len() != count {
        return false;
    }
    let mut random = 12345u32;
    let mut phase = 0.0;
    let increment = 110.0 / rate.as_f32();
    for v in &mut buffer[..count] {
        *v = match source {
            GrainSource::Saw => 2.0 * phase - 1.0,
            GrainSource::Triangle => {
                if phase < 0.5 {
                    4.0 * phase - 1.0
                } else {
                    3.0 - 4.0 * phase
                }
            }
            GrainSource::Sine => (std::f32::consts::TAU * phase).sin(),
            GrainSource::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            GrainSource::Noise => crate::node::kernels::clock_random(&mut random) * 2.0 - 1.0,
        };
        phase += increment;
        if phase >= 1.0 {
            phase -= 1.0;
        }
    }
    true
}

/// Downmix a prepared PCM sample into a mono grain table buffer.
pub(crate) fn prepare_grain_sample(
    sample: &crate::sample::PreparedSample,
    buffer: &mut [f32],
) -> bool {
    let count = sample.frame_count.as_u32() as usize;
    if count < 32 || buffer.len() != count {
        return false;
    }
    match sample.channels {
        crate::quantities::ChannelLayout::Mono => {
            buffer.copy_from_slice(&sample.frames[..count]);
        }
        crate::quantities::ChannelLayout::Stereo => {
            for (dst, pair) in buffer.iter_mut().zip(sample.frames.as_chunks::<2>().0) {
                *dst = (pair[0] + pair[1]) * 0.5;
            }
        }
    }
    true
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GranularOscState {
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) next: f32,
    pub(crate) playhead: f64,
    pub(crate) rng: u32,
    pub(crate) ping_pong: bool,
}
impl Default for GranularOscState {
    fn default() -> Self {
        Self {
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
            next: 0.0,
            playhead: 0.0,
            rng: 42,
            ping_pong: false,
        }
    }
}

/// Authored VocalTract controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VocalTractSettings {
    /// Tongue.
    pub tongue: crate::quantities::NormalizedValue,
    /// Constriction.
    pub constriction: crate::quantities::NormalizedValue,
    /// Lips.
    pub lips: crate::quantities::NormalizedValue,
    /// Length.
    pub length: crate::quantities::NormalizedValue,
    /// Nasality.
    pub nasality: crate::quantities::NormalizedValue,
    /// Breathiness.
    pub breathiness: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
}

pub(crate) mod tract;
pub use tract::VocalTractState;

/// Authored SpatialPanner controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialPannerSettings {
    /// X.
    pub x: crate::controller::BipolarValue,
    /// Y.
    pub y: crate::controller::BipolarValue,
    /// Z.
    pub z: crate::controller::BipolarValue,
    /// Diffusion.
    pub diffusion: crate::quantities::NormalizedValue,
    /// Er level.
    pub er_level: crate::quantities::NormalizedValue,
    /// Direct level.
    pub direct_level: crate::quantities::NormalizedValue,
    /// Absorption.
    pub absorption: crate::quantities::NormalizedValue,
    /// Air absorption.
    pub air_absorption: crate::quantities::NormalizedValue,
    /// Distance.
    pub distance: crate::quantities::NormalizedValue,
}

pub(crate) mod spatial;
pub use spatial::SpatialPannerState;

/// Authored Fof controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FofSettings {
    /// Vowel.
    pub vowel: crate::quantities::NormalizedValue,
    /// Formant shift.
    pub formant_shift: crate::quantities::NormalizedValue,
    /// Skirt.
    pub skirt: crate::quantities::NormalizedValue,
    /// Bandwidth.
    pub bandwidth: crate::quantities::NormalizedValue,
    /// Breathiness.
    pub breathiness: crate::quantities::NormalizedValue,
    /// Vibrato rate.
    pub vibrato_rate: crate::quantities::Hertz,
    /// Vibrato depth.
    pub vibrato_depth: crate::quantities::PitchCents,
    /// Unison voices.
    pub unison_voices: StepCount,
    /// Unison detune.
    pub unison_detune: crate::quantities::PitchCents,
    /// Unison spread.
    pub unison_spread: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
}

/// Authored VoiceSynth controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceSynthSettings {
    /// Vowel.
    pub vowel: crate::quantities::NormalizedValue,
    /// Formant shift.
    pub formant_shift: crate::quantities::NormalizedValue,
    /// Breathiness.
    pub breathiness: crate::quantities::NormalizedValue,
    /// Open quotient.
    pub open_quotient: crate::quantities::NormalizedValue,
    /// Tilt.
    pub tilt: crate::quantities::NormalizedValue,
    /// Vibrato rate.
    pub vibrato_rate: crate::quantities::Hertz,
    /// Vibrato depth.
    pub vibrato_depth: crate::quantities::PitchCents,
    /// Unison voices.
    pub unison_voices: StepCount,
    /// Unison detune.
    pub unison_detune: crate::quantities::PitchCents,
    /// Unison spread.
    pub unison_spread: crate::quantities::NormalizedValue,
    /// Level.
    pub level: crate::quantities::NormalizedValue,
}

pub(crate) mod choir;
pub use choir::ChoirState as VoiceSynthState;
pub use choir::ChoirState as FofState;

/// The settings of an amplifier that every source can move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceAmplifierSettings {
    pub level: crate::quantities::Gain,
    pub pan: crate::controller::BipolarValue,
}

/// Authored SidOscillator controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidOscillatorSettings {
    /// Authored noise seed.
    pub noise_seed: SidSeed,
    /// Authored freq reg.
    pub freq_reg: SidFrequencyRegister,
    /// Authored pw reg.
    pub pw_reg: SidPulseWidthRegister,
    /// Authored seq len.
    pub seq_len: SidSequenceLength,
    /// Authored seq rate.
    pub seq_rate: SidSequenceRate,
    /// Authored waveform steps.
    pub waveform_steps: [SidWaveformMask; 16],
    /// Authored seq freq mask.
    pub seq_freq_mask: SidFrequencyMask,
    /// Authored frequency steps.
    pub frequency_steps: [SidFrequencyRegister; 16],
    /// Triangle.
    pub triangle: bool,
    /// Sawtooth.
    pub sawtooth: bool,
    /// Pulse.
    pub pulse: bool,
    /// Noise.
    pub noise: bool,
    /// Track pitch.
    pub track_pitch: bool,
    /// Test.
    pub test: bool,
    /// Ring mod.
    pub ring_mod: bool,
    /// Hard sync.
    pub hard_sync: bool,
    /// Model.
    pub model: SidModel,
    /// Clock.
    pub clock: SidClock,
    /// Quality.
    pub quality: SidQuality,
    /// Dc block.
    pub dc_block: bool,
    /// Level.
    pub level: crate::quantities::Gain,
    /// Glide time.
    pub glide_time: crate::quantities::Seconds,
    /// Seq loop.
    pub seq_loop: bool,
}

pub(crate) mod sid;
pub use sid::SidOscillatorState;

/// Authored native Oscillator controls.
///
/// Audio-thread pitch and phase bounds: derived instantaneous base frequency is
/// clamped to `[0.01, 100_000]` Hz (`[1.0, 100_000]` Hz in linear FM mode), and
/// per-sample phase increment `dt` is clamped to `[0.0, 0.499]` turns per sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OscillatorSettings {
    /// Oscillator waveform shape.
    pub waveform: Waveform,
    /// Authored frequency at the reference note (A4 = 440 Hz).
    pub frequency: crate::quantities::Hertz,
    /// Fine tuning detune in cents.
    pub detune: crate::quantities::PitchCents,
    /// Coarse transpose in semitones.
    pub octave: crate::quantities::Semitones,
    /// Pulse duty cycle in `[0, 1]` (modulated with depth `0.49` when PWM is patched,
    /// and clamped to `[0.01, 0.99]` in Pulse mode).
    pub pulse_width: crate::quantities::NormalizedValue,
    /// Output linear gain.
    pub level: crate::quantities::Gain,
    /// Starting phase offset in turns `[0, 1]`.
    pub phase: crate::quantities::NormalizedValue,
    /// Frequency modulation law.
    pub fm_mode: FmMode,
    /// FM input attenuverter in `[-1, 1]`.
    pub fm_amount: crate::controller::BipolarValue,
    /// Intra-voice unison count (`1..=7`).
    pub unison_voices: OscillatorUnisonCount,
    /// Unison detune spread in cents.
    pub unison_detune: crate::quantities::PitchCents,
    /// Unison stereo pan spread in `[0, 1]`.
    pub unison_spread: crate::quantities::NormalizedValue,
    /// Deterministic phase randomization depth on note trigger in `[0, 1]`.
    pub unison_phase_random: crate::quantities::NormalizedValue,
    /// Cross-modulation input depth in `[0, 1]`.
    pub cross_mod_amount: crate::quantities::NormalizedValue,
    /// Anti-aliasing algorithm.
    pub anti_alias: AntiAliasMode,
    /// Per-oscillator portamento time (refused when nonzero until Stage 7).
    pub glide_time: crate::quantities::Seconds,
    /// Deterministic seed derived from authored node identity.
    pub seed: VoiceNoiseSeed,
}

pub(crate) mod oscillator;
pub use oscillator::{OscillatorState, PreparedOscillator};

/// Authored native multimode and character filter controls.
///
/// Audio-thread bounds: effective cutoff after key tracking and `cutoff_cv`
/// modulation is clamped to `[20.0, max(20.0, rate * 0.49)]` Hz; effective
/// resonance after `res_cv` modulation is clamped to `[0.0, 1.0]` (`0.999`
/// ceiling in ZDF SVF damping for stability).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultimodeFilterSettings {
    /// Filter response mode (Standard and Acid models).
    pub mode: FilterMode,
    /// Filter character model.
    pub model: FilterModel,
    /// Base cutoff frequency in Hz (`0 < cutoff < rate / 2`).
    pub cutoff: crate::quantities::Hertz,
    /// Normalized resonance in `[0, 1]`.
    pub resonance: crate::quantities::NormalizedValue,
    /// Instrument velocity sensitivity for up to four octaves of cutoff attenuation.
    pub velocity_sensitivity: crate::quantities::NormalizedValue,
    /// Keyboard tracking amount in `[0, 1]` relative to MIDI note 60 (C4).
    pub key_tracking: crate::quantities::NormalizedValue,
    /// Pre-filter / feedback drive linear gain (`>= 0`).
    pub drive: crate::quantities::Gain,
    /// Direct `cutoff_cv` envelope amount in `[-1, 1]` (±48 semitones at full scale).
    pub envelope_amount: crate::controller::BipolarValue,
    /// Direct `cutoff_cv` attenuverter in `[-1, 1]`.
    pub cutoff_mod: crate::controller::BipolarValue,
    /// `Fluid` model crossfade position in `[0, 1]` (`LP -> BP -> HP -> Notch`).
    pub morph: crate::quantities::NormalizedValue,
}

pub(crate) mod filter;
pub use filter::{MultimodeFilterState, PreparedMultimodeFilter};

pub(crate) mod envelope;
pub use envelope::{EnvelopeSettings, EnvelopeShaping, EnvelopeTimeScale};

impl KeyboardPannerSettings {
    /// Where a key sounds, from -1 at the left to 1 at the right.
    pub(crate) fn pan_of(&self, key: Option<f32>) -> f32 {
        let Some(key) = key else { return 0.0 };
        let position = (key - f32::from(self.center.as_u8())) / 44.0;
        let shaped = keyboard_position(position, self.curve);
        (shaped * self.spread.as_f32() * self.invert.multiplier()).clamp(-1.0, 1.0)
    }
}
pub(crate) fn keyboard_position(position: f32, curve: crate::controller::BipolarValue) -> f32 {
    let curve = curve.as_f32().clamp(-0.99, 0.99);
    if curve > 0.01 {
        position.signum() * position.abs().powf(1.0 + curve)
    } else if curve < -0.01 {
        position.signum() * position.abs().powf(1.0 / (1.0 - curve))
    } else {
        position
    }
}
pub(crate) fn grain_pitch_ratio(semitones: f32) -> f32 {
    (semitones / 12.0).exp2()
}

mod noise;
pub use noise::{ColorNoiseState, NoiseSettings};

/// Eight signed channel gains followed by a master gain and optional limiter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixerSettings {
    pub input_levels: [crate::quantities::Gain; 8],
    pub master: crate::quantities::Gain,
    pub mute: bool,
    pub limiter_enabled: bool,
}

/// The gains of a mixer, on their way to what the settings say.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MixerState {
    pub(crate) inputs: [crate::dsp::Glide; 8],
    pub(crate) master: crate::dsp::Glide,
}

/// How much of a modulation goes on to its target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulationAmountSettings {
    pub amount: crate::controller::BipolarValue,
}

pub(crate) mod wavetable;
pub use wavetable::{WavetableSettings, WavetableSource, WavetableState, WavetableWarp};

pub(crate) mod mseg;
pub use mseg::{MsegSegment, MsegSettings, MsegSlot, MsegState};

pub(crate) mod cv_utilities;
pub(crate) use cv_utilities::slew_time_ms;
pub use cv_utilities::{
    AttenuverterSettings, ClockDividerSettings, ClockDividerState, SampleHoldMode,
    SampleHoldSettings, SampleHoldSource, SampleHoldState, SlewLimiterSettings, SlewLimiterState,
    SlewShape,
};

/// Authored CombFilter voice controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombFilterSettings {
    /// Base resonant frequency in Hz (`20.0..=20000.0`).
    pub frequency: crate::quantities::Hertz,
    /// Pitch key-tracking amount (`0.0..=1.0`, referenced to MIDI 60 / C4).
    pub key_tracking: crate::quantities::NormalizedValue,
    /// Positive (all harmonics) or negative (odd harmonics) comb polarity.
    pub polarity: Polarity,
    /// Feedback gain (`0.0..=0.99`, strictly below unity with unity-gain Thiran allpass).
    pub feedback: crate::quantities::NormalizedValue,
    /// One-pole lowpass damping inside the feedback loop (`0.0..=1.0`).
    pub damping: crate::quantities::NormalizedValue,
    /// Feedforward comb blend (`0.0..=1.0`).
    pub feedforward: crate::quantities::NormalizedValue,
    /// Dry/wet mix (`0.0..=1.0`).
    pub mix: crate::quantities::NormalizedValue,
}

impl Default for CombFilterSettings {
    fn default() -> Self {
        Self {
            frequency: crate::quantities::Hertz::new(220.0).unwrap_or(crate::quantities::Hertz::A4),
            key_tracking: crate::quantities::NormalizedValue::ZERO,
            polarity: Polarity::Normal,
            feedback: crate::quantities::NormalizedValue::new(0.7)
                .unwrap_or(crate::quantities::NormalizedValue::ZERO),
            damping: crate::quantities::NormalizedValue::new(0.25)
                .unwrap_or(crate::quantities::NormalizedValue::ZERO),
            feedforward: crate::quantities::NormalizedValue::ZERO,
            mix: crate::quantities::NormalizedValue::FULL,
        }
    }
}

/// Per-voice state for [`CombFilterSettings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombFilterState {
    pub(crate) write: usize,
    pub(crate) lp: f32,
    pub(crate) key_number: f32,
}

impl Default for CombFilterState {
    fn default() -> Self {
        Self {
            write: 0,
            lp: 0.0,
            key_number: 60.0,
        }
    }
}

/// Authored per-operator controls for [`FmSynthSettings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FmOperatorSettings {
    /// Frequency ratio relative to the voice pitch (`0.125..=32.0`).
    pub ratio: crate::quantities::Ratio,
    /// Fine pitch offset in cents (`-100.0..=100.0`).
    pub detune: crate::quantities::PitchCents,
    /// Operator output or modulation depth (`0.0..=1.0`).
    pub level: crate::quantities::NormalizedValue,
    /// Operator waveform (`Sine` or `Triangle`).
    pub waveform: FmWaveform,
    /// Envelope attack time in seconds.
    pub attack: crate::quantities::Seconds,
    /// Envelope decay time in seconds.
    pub decay: crate::quantities::Seconds,
    /// Envelope sustain level (`0.0..=1.0`).
    pub sustain: crate::quantities::NormalizedValue,
    /// Envelope release time in seconds.
    pub release: crate::quantities::Seconds,
}

impl FmOperatorSettings {
    fn default_op(ratio: f32, detune: f32, level: f32, a: f32, d: f32, s: f32, r: f32) -> Self {
        Self {
            ratio: crate::quantities::Ratio::new(ratio).unwrap_or(crate::quantities::Ratio::UNITY),
            detune: crate::quantities::PitchCents::new(detune)
                .unwrap_or(crate::quantities::PitchCents::ZERO),
            level: crate::quantities::NormalizedValue::new(level)
                .unwrap_or(crate::quantities::NormalizedValue::FULL),
            waveform: FmWaveform::Sine,
            attack: crate::quantities::Seconds::new(a).unwrap_or(crate::quantities::Seconds::ZERO),
            decay: crate::quantities::Seconds::new(d).unwrap_or(crate::quantities::Seconds::ZERO),
            sustain: crate::quantities::NormalizedValue::new(s)
                .unwrap_or(crate::quantities::NormalizedValue::ZERO),
            release: crate::quantities::Seconds::new(r).unwrap_or(crate::quantities::Seconds::ZERO),
        }
    }
}

impl Default for FmOperatorSettings {
    fn default() -> Self {
        Self::default_op(1.0, 0.0, 1.0, 0.005, 0.4, 0.8, 0.25)
    }
}

/// Authored 4-operator FM synthesizer controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FmSynthSettings {
    /// Routing topology shared by DSP and Studio card diagram.
    pub algorithm: FmAlgorithm,
    /// Operator 4 self-feedback amount (`0.0..=1.0`, scaled up to 4 rad).
    pub feedback: crate::quantities::NormalizedValue,
    /// Global inter-operator phase modulation index (`0.0..=16.0` rad).
    pub index: crate::quantities::Gain,
    /// Velocity sensitivity scaling modulation index (`0.0..=1.0`).
    pub index_velocity: crate::quantities::NormalizedValue,
    /// Master output level (`0.0..=1.0`).
    pub level: crate::quantities::NormalizedValue,
    /// Local portamento glide time in seconds (`0.0` inherits instrument glide).
    pub glide_time: crate::quantities::Seconds,
    /// Fixed four FM operators (`ops[0]` = Op 1 .. `ops[3]` = Op 4 with self-feedback).
    pub ops: [FmOperatorSettings; 4],
}

impl Default for FmSynthSettings {
    fn default() -> Self {
        Self {
            algorithm: FmAlgorithm::DualStack,
            feedback: crate::quantities::NormalizedValue::ZERO,
            index: crate::quantities::Gain::new(2.0).unwrap_or(crate::quantities::Gain::UNITY),
            index_velocity: crate::quantities::NormalizedValue::new(0.5)
                .unwrap_or(crate::quantities::NormalizedValue::ZERO),
            level: crate::quantities::NormalizedValue::new(0.8)
                .unwrap_or(crate::quantities::NormalizedValue::FULL),
            glide_time: crate::quantities::Seconds::ZERO,
            ops: [
                FmOperatorSettings::default_op(1.0, 0.0, 1.0, 0.005, 0.4, 0.8, 0.25),
                FmOperatorSettings::default_op(2.0, 0.0, 0.6, 0.002, 0.35, 0.2, 0.2),
                FmOperatorSettings::default_op(1.0, 4.0, 0.7, 0.01, 0.6, 0.6, 0.3),
                FmOperatorSettings::default_op(3.0, -4.0, 0.4, 0.002, 0.25, 0.1, 0.15),
            ],
        }
    }
}

/// Per-operator linear ADSR state reusing [`crate::node::kernels::Segment`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FmOperatorEnvState {
    pub(crate) segment: crate::node::kernels::Segment,
    pub(crate) level: f32,
    pub(crate) start: f32,
    pub(crate) target: f32,
    pub(crate) step: f32,
    pub(crate) remaining: crate::quantities::SegmentFrames,
    pub(crate) total: crate::quantities::SegmentFrames,
}

impl Default for FmOperatorEnvState {
    fn default() -> Self {
        Self {
            segment: crate::node::kernels::Segment::Idle,
            level: 0.0,
            start: 0.0,
            target: 0.0,
            step: 0.0,
            remaining: crate::quantities::SegmentFrames::NONE,
            total: crate::quantities::SegmentFrames::NONE,
        }
    }
}

/// Per-voice state for [`FmSynthSettings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FmSynthState {
    pub(crate) phases: [f64; 4],
    pub(crate) envs: [FmOperatorEnvState; 4],
    pub(crate) fb0: f32,
    pub(crate) fb1: f32,
    pub(crate) pitch: crate::quantities::Hertz,
    pub(crate) glide: PitchGlideState,
    pub(crate) velocity: f32,
    pub(crate) held: bool,
    pub(crate) active: bool,
}

impl Default for FmSynthState {
    fn default() -> Self {
        Self {
            phases: [0.0; 4],
            envs: [FmOperatorEnvState::default(); 4],
            fb0: 0.0,
            fb1: 0.0,
            pitch: crate::quantities::Hertz::A4,
            glide: PitchGlideState::default(),
            velocity: 1.0,
            held: false,
            active: false,
        }
    }
}
