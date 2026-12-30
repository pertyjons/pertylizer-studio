//! Reference-free authored configurations, not renderer admission or V1 conversion.
//! Physical values may exceed an initial renderer's supported execution subset.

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

macro_rules! definition {
    ($name:ident { $($field:ident:$ty:ty),+ $(,)? }) => {
        #[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $(pub $field:$ty),+ }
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
