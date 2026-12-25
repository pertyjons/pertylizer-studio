//! Reference-free authored configurations, not renderer admission or V1 conversion.
//! Physical values may exceed an initial renderer's supported execution subset.

#[path = "snapshot_storage/native.rs"]
mod snapshot_backing;

pub(crate) mod decimal;
mod values;
use crate::{
    choices::{
        ChaoticSystem, DelayMode, DistortionMode, EasingCurve, FftSizeOption, FilterMode,
        FilterModel, GrainSource, GrainWindow, ImpulseResponse, KineticLoopMode, LfoWaveform,
        MathAlgo, MechanicalNoiseType, NoiseType, Polarity, ReverseGateMode, ReverseGateTrigger,
        SidClock, SidModel, SidQuality, SubOscOctave, SubOscWaveform, TuringScale, Waveform,
        WaveshaperCurve, WavetableSelect,
    },
    sampling::UnitValue,
    values::{AuthoredCents, BipolarAmount, Frequency, GlideTime, LinearGain, ModulationRate, Pan},
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
pub use values::{
    AttackTransient, AuthoredBeatDivision, AuthoredDecibels, AuthoredMilliseconds, AuthoredSeconds,
    AuthoredSemitones, BbdTime, ChaosRate, ChorusVoiceCount, CompressionRatio, ContinuousBitDepth,
    ConvolverDecay, CrossoverFrequency, CurveShape, DetectorFilter, DetectorHold, DriftRate,
    EnsembleDelay, EnsembleDepth, EnsembleRate, EnsembleVoices, EuclideanPulses, EuclideanRotation,
    EuclideanSteps, FlangerDelay, FollowerAttack, FollowerRelease, FooglersFeedback, FooglersTap,
    FormantCutoff, GateSeed, GateTime, GrainBufferTime, GrainSize, KeyboardCenter, KineticDuration,
    LaCrossfadeTime, LadderCutoff, MidSideGain, ModalModes, ModalNote, MsegActiveCount,
    MsegSegmentSlot, Octaves, PhaseCycle, PhaserCenter, QualityFactor, ReverseThreshold,
    ReverseWindow, RingFrequency, SID_NOISE_SEED_MAX, ShiftFrequency, ShimmerPitch,
    ShimmerPreDelay, SidFrequencyMask, SidFrequencyRegister, SidPulseWidthRegister,
    SidRegisterRange, SidSeed, SidSequenceLength, SidSequenceRate, SidWaveformMask,
    SignedAmplitude, SweepFeedback, SweepRate, TiltCenterFrequency, TimeMultiplier, TrackerMaximum,
    TrackerMinimum, TransientGain, TransientWindow, TuringLength, VibeFeedback, VibeRate,
    VocoderWindow, VoiceFrequency, VoiceLevel,
};
pub use values::{BbdSecondsToken, DriftHertzToken, FooglersFractionToken};

// Only explicitly reference-free values can enter the scalar copy helper.
// A later persistent ID/reference field must acquire its own classified walker.
trait PlainNativeValue: Clone {}
macro_rules! plain {
    ($($ty:ty),+ $(,)?) => { $(impl PlainNativeValue for $ty {})+ };
}
plain!(
    bool,
    Octaves,
    DelayMode,
    DistortionMode,
    FilterMode,
    FilterModel,
    LfoWaveform,
    NoiseType,
    WavetableSelect,
    UnitValue,
    AuthoredCents,
    BipolarAmount,
    Frequency,
    GlideTime,
    LinearGain,
    ModulationRate,
    Pan,
    AuthoredBeatDivision,
    AuthoredDecibels,
    AuthoredMilliseconds,
    AuthoredSeconds,
    ChorusVoiceCount,
    CompressionRatio,
    ContinuousBitDepth,
    CurveShape,
    MsegActiveCount,
    MsegSegmentSlot,
    PhaseCycle,
    QualityFactor,
    SignedAmplitude,
    WaveshaperCurve,
    SweepRate,
    SweepFeedback,
    PhaserCenter,
    VibeRate,
    VibeFeedback,
    FlangerDelay,
    EnsembleRate,
    EnsembleDepth,
    EnsembleDelay,
    EnsembleVoices,
    TransientGain,
    TransientWindow,
    CrossoverFrequency,
    ShiftFrequency,
    BbdTime,
    ReverseWindow,
    ReverseThreshold,
    GateTime,
    GrainBufferTime,
    GrainSize,
    ShimmerPreDelay,
    ShimmerPitch,
    ModalNote,
    ModalModes,
    VocoderWindow,
    ReverseGateMode,
    ReverseGateTrigger,
    VoiceFrequency,
    VoiceLevel,
    RingFrequency,
    LadderCutoff,
    FormantCutoff,
    FollowerAttack,
    FollowerRelease,
    DriftRate,
    SubOscWaveform,
    SubOscOctave,
    MechanicalNoiseType,
    Waveform,
    DetectorFilter,
    DetectorHold,
    LaCrossfadeTime,
    ChaosRate,
    ConvolverDecay,
    FooglersTap,
    FooglersFeedback,
    KineticDuration,
    AttackTransient,
    TrackerMinimum,
    TrackerMaximum,
    EuclideanSteps,
    EuclideanRotation,
    EuclideanPulses,
    KeyboardCenter,
    SidSeed,
    SidFrequencyRegister,
    SidPulseWidthRegister,
    SidSequenceLength,
    SidSequenceRate,
    SidWaveformMask,
    SidFrequencyMask,
    TuringLength,
    GateSeed,
    AuthoredSemitones,
    ChaoticSystem,
    EasingCurve,
    FftSizeOption,
    GrainSource,
    GrainWindow,
    ImpulseResponse,
    KineticLoopMode,
    MathAlgo,
    Polarity,
    SidClock,
    SidModel,
    SidQuality,
    TuringScale,
    MidSideGain,
    TiltCenterFrequency,
    TimeMultiplier
);
impl<T: PlainNativeValue, const N: usize> PlainNativeValue for [T; N] {}
fn clone_plain<T: PlainNativeValue>(value: &T) -> T {
    value.clone()
}
macro_rules! definition {
    ($name:ident { $($field:ident:$ty:ty),+ $(,)? }) => {
        #[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $(pub $field:$ty),+ }
        crate::snapshot_storage::fields!($name { $($field),+ });
        impl $name {
            pub(crate) fn copy_authoring(&self)->Self { Self { $($field:clone_plain(&self.$field)),+ } }
        }
        impl PlainNativeValue for $name {}
    };
}

mod analysis;
pub use analysis::*;
mod effects;
pub use effects::*;
mod filters;
pub use filters::*;
mod generators;
pub use generators::*;
mod mixing;
pub use mixing::*;
mod modulators;
pub use modulators::*;
mod mseg;
pub use mseg::*;
