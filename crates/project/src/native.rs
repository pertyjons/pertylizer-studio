//! Reference-free authored configurations, not renderer admission or V1 conversion.
//! Physical values may exceed an initial renderer's supported execution subset.

pub(crate) mod decimal;
pub(crate) mod values;
use crate::{
    identity::SampleId,
    sampling::{SampleRegion, UnitValue},
    values::{AuthoredCents, BipolarAmount, Frequency, GlideTime, LinearGain, ModulationRate, Pan},
};
use perty_core::{
    effects::{
        ChannelMode, CompressorDetector, DelayMode, DistortionMode, EqShape, FftSizeOption,
        FrequencyShifterMode, ImpulseResponse, ReverseGateMode, ReverseGateTrigger,
        WaveshaperCurve,
    },
    filter::{FilterMode, FilterModel},
    midi::MidiNote,
    modulation::{
        EasingCurve, KineticLoopMode, LfoWaveform, Polarity, SampleHoldMode, SampleHoldSource,
        SlewShape, TuringScale,
    },
    oscillator::{
        ChaoticSystem, FmAlgorithm, FmWaveform, GrainSource, GrainWindow, LaAttackType, MathAlgo,
        MechanicalNoiseType, NoiseType, SubOscOctave, SubOscWaveform, Waveform, WavetableSelect,
        WavetableWarp,
    },
    sampler::PlayDirection,
    sid::{SidClock, SidModel, SidQuality},
};
use serde::{Deserialize, Serialize};

pub use perty_core::sid::{
    SidFrequencyMask, SidFrequencyRegister, SidPulseWidthRegister, SidRegisterRange, SidSeed,
    SidSequenceLength, SidSequenceRate, SidWaveformMask,
};
pub use values::{
    AttackTransient, AttenuverterScale, AuthoredBeatDivision, AuthoredDecibels,
    AuthoredMilliseconds, AuthoredSeconds, AuthoredSemitones, BbdTime, CarrierRatio, ChaosRate,
    ChoirVoices, ChorusVoiceCount, ClockDivideFactor, ClockDividePhase, ClockPulseWidth,
    CombFeedback, CompressionRatio, ContinuousBitDepth, ConvolverDecay, CrossoverFrequency,
    CurveShape, DelayHighCut, DetectorFilter, DetectorHold, DriftRate, EnsembleDelay,
    EnsembleDepth, EnsembleRate, EnsembleVoices, EuclideanPulses, EuclideanRotation,
    EuclideanSteps, FlangerDelay, FmIndex, FmOperatorDetune, FmOperatorRatio, FollowerAttack,
    FollowerRelease, FooglersFeedback, FooglersTap, FormantCutoff, GateSeed, GateTime,
    GrainBufferTime, GrainSize, GranularScanRate, KeyboardCenter, KineticDuration, LaCrossfadeTime,
    LadderCutoff, MidSideGain, ModalModes, ModalNote, MsegActiveCount, MsegSegmentSlot, Octaves,
    PhaseCycle, PhaserCenter, QualityFactor, ReverseThreshold, ReverseWindow, RingFrequency,
    SampleHoldSlew, ShiftFrequency, ShimmerPitch, ShimmerPreDelay, SignedAmplitude, SlewTime,
    SweepFeedback, SweepRate, TiltCenterFrequency, TimeMultiplier, TrackerMaximum, TrackerMinimum,
    TransientGain, TransientWindow, TuringLength, VibeFeedback, VibeRate, VocoderOrder,
    VocoderWindow, VoiceFrequency, VoiceLevel, WavetableFrameSize,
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
