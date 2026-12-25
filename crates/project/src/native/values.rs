//! Checked authoring quantities; runtime capability admission is separate.
#[path = "../snapshot_storage/native/values.rs"]
mod snapshot_backing;

use crate::{
    sampling::UnitValue,
    values::{BipolarAmount, ValueError, parse_scalar, scalar, scalar_unit},
};
use perty_core::{
    BipolarValue, Decibels, Gain, Hertz, Milliseconds, NormalizedValue, Ratio, Seconds, Semitones,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

scalar_unit!(
    AuthoredSeconds,
    Seconds,
    as_seconds,
    |v: f32| v >= 0.0,
    true
);
scalar_unit!(
    AuthoredMilliseconds,
    Milliseconds,
    as_milliseconds,
    |v: f32| v >= 0.0,
    true
);
// Validate the source decimal before binary32 rounding, including fractional endpoints.
macro_rules! bounded_effect_value {
    ($name:ident, $unit:ty, $get:ident, $lo:literal, $hi:literal) => {
        #[derive(Debug, Clone, Copy, PartialEq)]
        #[must_use]
        pub struct $name($unit);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn $get(self) -> $unit {
                self.0
            }
        }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_f32(self.0.as_f32())
            }
        }
        impl TryFrom<$unit> for $name {
            type Error = ValueError;
            fn try_from(value: $unit) -> Result<Self, Self::Error> {
                if !($lo..=$hi).contains(&value.as_f32()) {
                    return Err(ValueError::Range);
                }
                Ok(Self(value))
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let value =
                    bounded_scalar(d, stringify!($lo).as_bytes(), stringify!($hi).as_bytes())?;
                let unit = <$unit>::new(value).map_err(|_| de::Error::custom(ValueError::Range))?;
                Self::try_from(unit).map_err(de::Error::custom)
            }
        }
    };
    ($name:ident, $unit:ty, $get:ident, $lo:literal, $hi:literal, $encoder:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq)]
        #[must_use]
        pub struct $name($unit);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn $get(self) -> $unit {
                self.0
            }
        }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $encoder(&self.0, serializer)
            }
        }
        impl TryFrom<$unit> for $name {
            type Error = ValueError;
            fn try_from(value: $unit) -> Result<Self, Self::Error> {
                if !($lo..=$hi).contains(&value.as_f32()) {
                    return Err(ValueError::Range);
                }
                Ok(Self(value))
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let value =
                    bounded_scalar(d, stringify!($lo).as_bytes(), stringify!($hi).as_bytes())?;
                let unit = <$unit>::new(value).map_err(|_| de::Error::custom(ValueError::Range))?;
                Self::try_from(unit).map_err(de::Error::custom)
            }
        }
    };
}
bounded_effect_value!(TransientGain, Decibels, as_decibels, -24.0, 24.0);
bounded_effect_value!(TransientWindow, Milliseconds, as_milliseconds, 1.0, 50.0);
bounded_effect_value!(CrossoverFrequency, Hertz, as_hertz, 20.0, 20000.0);
bounded_effect_value!(ShiftFrequency, Hertz, as_hertz, -1000.0, 1000.0);
bounded_effect_value!(VocoderWindow, Milliseconds, as_milliseconds, 5.0, 50.0);
// JSON Value may widen binary32 before serialization. Encode the decimal minimum
// explicitly and retain native binary32 serialization for every other request.
fn serialize_drift_hertz_f32<S: Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
    if value.to_bits() == 0.01_f32.to_bits() {
        serializer.serialize_f64(0.01)
    } else {
        serializer.serialize_f32(*value)
    }
}

fn serialize_drift_hertz<S: Serializer>(value: &Hertz, serializer: S) -> Result<S::Ok, S::Error> {
    serialize_drift_hertz_f32(&value.as_f32(), serializer)
}

#[derive(Serialize)]
#[serde(transparent)]
#[must_use]
pub struct DriftHertzToken(#[serde(serialize_with = "serialize_drift_hertz_f32")] f32);
impl DriftHertzToken {
    pub fn try_new(value: f32) -> Result<Self, ValueError> {
        if !value.is_finite() {
            return Err(ValueError::Scalar);
        }
        Ok(Self(value))
    }
}

fn serialize_bbd_seconds_f32<S: Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
    if value.to_bits() == 0.01_f32.to_bits() {
        serializer.serialize_f64(0.01)
    } else {
        serializer.serialize_f32(*value)
    }
}

fn serialize_bbd_seconds<S: Serializer>(value: &Seconds, serializer: S) -> Result<S::Ok, S::Error> {
    serialize_bbd_seconds_f32(&value.as_f32(), serializer)
}

#[derive(Serialize)]
#[serde(transparent)]
#[must_use]
pub struct BbdSecondsToken(#[serde(serialize_with = "serialize_bbd_seconds_f32")] f32);
impl BbdSecondsToken {
    pub fn try_new(value: f32) -> Result<Self, ValueError> {
        if !value.is_finite() {
            return Err(ValueError::Scalar);
        }
        Ok(Self(value))
    }
}

bounded_effect_value!(
    BbdTime,
    Seconds,
    as_seconds,
    0.01,
    1.0,
    serialize_bbd_seconds
);
bounded_effect_value!(ReverseWindow, Milliseconds, as_milliseconds, 100.0, 2000.0);
bounded_effect_value!(ReverseThreshold, Decibels, as_decibels, -60.0, 0.0);
bounded_effect_value!(GateTime, Milliseconds, as_milliseconds, 20.0, 500.0);
bounded_effect_value!(GrainBufferTime, Seconds, as_seconds, 0.5, 4.0);
bounded_effect_value!(GrainSize, Milliseconds, as_milliseconds, 10.0, 120.0);
bounded_effect_value!(ShimmerPreDelay, Seconds, as_seconds, 0.0, 0.5);
bounded_effect_value!(ShimmerPitch, Semitones, as_semitones, -12.0, 24.0);
scalar_unit!(VoiceFrequency, Hertz, as_hertz, |v: f32| v >= 0.0, true);
bounded_effect_value!(VoiceLevel, Gain, as_gain, 0.0, 1.0);
bounded_effect_value!(RingFrequency, Hertz, as_hertz, 0.1, 20000.0);
bounded_effect_value!(LadderCutoff, Hertz, as_hertz, 20.0, 20000.0);
bounded_effect_value!(FormantCutoff, Hertz, as_hertz, 200.0, 5000.0);
bounded_effect_value!(FollowerAttack, Milliseconds, as_milliseconds, 0.1, 100.0);
bounded_effect_value!(FollowerRelease, Milliseconds, as_milliseconds, 1.0, 1000.0);
bounded_effect_value!(DriftRate, Hertz, as_hertz, 0.01, 5.0, serialize_drift_hertz);
bounded_effect_value!(SweepRate, Hertz, as_hertz, 0.05, 5.0);
bounded_effect_value!(SweepFeedback, BipolarValue, as_bipolar, -0.95, 0.95);
bounded_effect_value!(PhaserCenter, Hertz, as_hertz, 100.0, 4000.0);
bounded_effect_value!(VibeRate, Hertz, as_hertz, 0.1, 10.0);
bounded_effect_value!(VibeFeedback, NormalizedValue, as_normalized, 0.0, 0.95);
bounded_effect_value!(FlangerDelay, Milliseconds, as_milliseconds, 0.1, 10.0);
bounded_effect_value!(EnsembleRate, Hertz, as_hertz, 0.2, 1.5);
bounded_effect_value!(EnsembleDepth, Milliseconds, as_milliseconds, 0.2, 2.5);
bounded_effect_value!(EnsembleDelay, Milliseconds, as_milliseconds, 5.0, 20.0);
/// Authored mid or side gain, bounded to ±12 dB.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct MidSideGain(Decibels);
crate::snapshot_storage::scalar!(MidSideGain);
impl MidSideGain {
    pub const fn as_decibels(self) -> Decibels {
        self.0
    }
}
impl Serialize for MidSideGain {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}
impl TryFrom<Decibels> for MidSideGain {
    type Error = ValueError;
    fn try_from(value: Decibels) -> Result<Self, Self::Error> {
        if (-12.0..=12.0).contains(&value.as_f32()) {
            Ok(Self(value))
        } else {
            Err(ValueError::Range)
        }
    }
}
impl<'de> Deserialize<'de> for MidSideGain {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
        let text = raw.get().trim();
        if super::decimal::compare_integer(text.strip_prefix('-').unwrap_or(text), b"12")
            .map_err(de::Error::custom)?
            .is_gt()
        {
            return Err(de::Error::custom(ValueError::Range));
        }
        let value = parse_scalar(text).map_err(de::Error::custom)?;
        let db = Decibels::new(value).map_err(|_| de::Error::custom(ValueError::Range))?;
        Self::try_from(db).map_err(de::Error::custom)
    }
}
/// Authored pivot of the Tilt EQ in hertz.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct TiltCenterFrequency(Hertz);
crate::snapshot_storage::scalar!(TiltCenterFrequency);
impl TiltCenterFrequency {
    pub const fn as_hertz(self) -> Hertz {
        self.0
    }
}
impl Serialize for TiltCenterFrequency {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}
impl TryFrom<Hertz> for TiltCenterFrequency {
    type Error = ValueError;
    fn try_from(value: Hertz) -> Result<Self, Self::Error> {
        if (100.0..=8000.0).contains(&value.as_f32()) {
            Ok(Self(value))
        } else {
            Err(ValueError::Range)
        }
    }
}
impl<'de> Deserialize<'de> for TiltCenterFrequency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = bounded_scalar(deserializer, b"100", b"8000")?;
        let hz = Hertz::new(value).map_err(|_| de::Error::custom(ValueError::Range))?;
        Self::try_from(hz).map_err(de::Error::custom)
    }
}
scalar_unit!(AuthoredDecibels, Decibels, as_decibels, |_: f32| true, true);
scalar_unit!(SignedAmplitude, Gain, as_gain, |_: f32| true, true);

/// Positive finite authored tempo-sync beat division (beats per cycle).
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct AuthoredBeatDivision(f32);
crate::snapshot_storage::scalar!(AuthoredBeatDivision);
impl AuthoredBeatDivision {
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
impl PartialEq for AuthoredBeatDivision {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}
impl Eq for AuthoredBeatDivision {}
impl TryFrom<f32> for AuthoredBeatDivision {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if !value.is_finite() || value <= 0.0 {
            return Err(ValueError::Range);
        }
        Ok(Self(value))
    }
}
impl<'de> Deserialize<'de> for AuthoredBeatDivision {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = scalar(deserializer)?;
        Self::try_from(raw).map_err(de::Error::custom)
    }
}

/// Authored integer octave offset.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
#[must_use]
pub struct Octaves(i32);
crate::snapshot_storage::scalar!(Octaves);
impl Octaves {
    pub const ZERO: Self = Self(0);
    pub const fn new(octaves: i32) -> Self {
        Self(octaves)
    }
    pub const fn as_i32(self) -> i32 {
        self.0
    }
}
impl From<i32> for Octaves {
    fn from(value: i32) -> Self {
        Self(value)
    }
}
impl From<Octaves> for i32 {
    fn from(value: Octaves) -> Self {
        value.0
    }
}

macro_rules! positive {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Serialize)]
        #[serde(transparent)]
        #[must_use]
        pub struct $name(f32);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn as_f32(self) -> f32 {
                self.0
            }
        }
        impl TryFrom<f32> for $name {
            type Error = ValueError;
            fn try_from(value: f32) -> Result<Self, Self::Error> {
                if !value.is_finite() || value <= 0.0 {
                    return Err(ValueError::Range);
                }
                Ok(Self(value))
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::try_from(scalar(deserializer)?).map_err(de::Error::custom)
            }
        }
    };
}
positive!(TimeMultiplier);
positive!(QualityFactor);

/// A curve shape has its own API type; its exact bipolar numeric law is shared.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct CurveShape(BipolarAmount);
impl CurveShape {
    pub const fn as_f32(self) -> f32 {
        self.0.as_bipolar().as_f32()
    }
}
impl TryFrom<f32> for CurveShape {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        BipolarAmount::try_from(value).map(Self)
    }
}

/// Canonical phase in cycles; external values never wrap into another phase.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct PhaseCycle(UnitValue);
impl PhaseCycle {
    pub const fn as_f32(self) -> f32 {
        self.0.as_normalized().as_f32()
    }
}
impl TryFrom<f32> for PhaseCycle {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        let value = UnitValue::try_from(value).map_err(|_| ValueError::Range)?;
        if value.as_normalized().as_f32() >= 1.0 {
            return Err(ValueError::Range);
        }
        Ok(Self(value))
    }
}
impl<'de> Deserialize<'de> for PhaseCycle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = UnitValue::deserialize(deserializer)?;
        Self::try_from(value.as_normalized().as_f32()).map_err(de::Error::custom)
    }
}

/// The bitcrusher's continuous depth: fractional bits intentionally change sound.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct ContinuousBitDepth(f32);
impl ContinuousBitDepth {
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
impl TryFrom<f32> for ContinuousBitDepth {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if !value.is_finite() || !(1.0..=16.0).contains(&value) {
            return Err(ValueError::Range);
        }
        Ok(Self(value))
    }
}
impl<'de> Deserialize<'de> for ContinuousBitDepth {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(bounded_scalar(deserializer, b"1", b"16")?).map_err(de::Error::custom)
    }
}

fn bounded_scalar<'de, D: Deserializer<'de>>(
    deserializer: D,
    lower: &[u8],
    upper: &[u8],
) -> Result<f32, D::Error> {
    use std::cmp::Ordering;
    let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
    let text = raw.get().trim();
    if super::decimal::compare_integer(text, lower).map_err(de::Error::custom)? == Ordering::Less
        || super::decimal::compare_integer(text, upper).map_err(de::Error::custom)?
            == Ordering::Greater
    {
        return Err(de::Error::custom(ValueError::Range));
    }
    parse_scalar(text).map_err(de::Error::custom)
}

macro_rules! checked_integer {
    ($name:ident,$raw:ty,$serde_type:literal,$accessor:ident,$valid:expr) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from=$serde_type,into=$serde_type)]
        #[must_use]
        pub struct $name($raw);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn $accessor(self) -> $raw {
                self.0
            }
        }
        impl TryFrom<$raw> for $name {
            type Error = ValueError;
            fn try_from(value: $raw) -> Result<Self, Self::Error> {
                if !($valid)(value) {
                    return Err(ValueError::Range);
                }
                Ok(Self(value))
            }
        }
        impl From<$name> for $raw {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}
scalar_unit!(
    AuthoredSemitones,
    Semitones,
    as_semitones,
    |_: f32| true,
    true
);
/// Source-authored 32-bit seed for Random Gates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct GateSeed(u32);
crate::snapshot_storage::scalar!(GateSeed);
impl GateSeed {
    pub const fn new(value: u32) -> Self {
        Self(value)
    }
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}
bounded_effect_value!(DetectorFilter, Hertz, as_hertz, 20.0, 1000.0);
bounded_effect_value!(DetectorHold, Milliseconds, as_milliseconds, 1.0, 500.0);
bounded_effect_value!(LaCrossfadeTime, Milliseconds, as_milliseconds, 1.0, 500.0);
bounded_effect_value!(
    ChaosRate,
    Hertz,
    as_hertz,
    0.01,
    20.0,
    serialize_drift_hertz
);

/// Authored convolver impulse-response decay trim (`[0.1, 1.0]`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct ConvolverDecay(f32);
crate::snapshot_storage::scalar!(ConvolverDecay);
impl ConvolverDecay {
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
impl TryFrom<f32> for ConvolverDecay {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if !value.is_finite() || !(0.1..=1.0).contains(&value) {
            return Err(ValueError::Range);
        }
        Ok(Self(value))
    }
}
impl<'de> Deserialize<'de> for ConvolverDecay {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = bounded_scalar(d, b"0.1", b"1.0")?;
        Self::try_from(value).map_err(de::Error::custom)
    }
}

bounded_effect_value!(
    FooglersTap,
    NormalizedValue,
    as_normalized,
    0.01,
    1.0,
    serialize_fooglers_fraction
);
bounded_effect_value!(
    FooglersFeedback,
    NormalizedValue,
    as_normalized,
    0.0,
    0.99,
    serialize_fooglers_fraction
);
bounded_effect_value!(
    KineticDuration,
    Seconds,
    as_seconds,
    0.01,
    10.0,
    serialize_bbd_seconds
);
bounded_effect_value!(AttackTransient, Milliseconds, as_milliseconds, 1.0, 200.0);
bounded_effect_value!(TrackerMinimum, Hertz, as_hertz, 20.0, 500.0);
bounded_effect_value!(TrackerMaximum, Hertz, as_hertz, 200.0, 8000.0);
fn serialize_fooglers_fraction_f32<S: Serializer>(
    value: &f32,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if value.to_bits() == 0.01_f32.to_bits() {
        serializer.serialize_f64(0.01)
    } else if value.to_bits() == 0.99_f32.to_bits() {
        serializer.serialize_f64(0.99)
    } else {
        serializer.serialize_f32(*value)
    }
}

fn serialize_fooglers_fraction<S: Serializer>(
    value: &NormalizedValue,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize_fooglers_fraction_f32(&value.as_f32(), serializer)
}
#[derive(Serialize)]
#[serde(transparent)]
#[must_use]
pub struct FooglersFractionToken(#[serde(serialize_with = "serialize_fooglers_fraction_f32")] f32);
impl FooglersFractionToken {
    pub fn try_new(value: f32) -> Result<Self, ValueError> {
        if !value.is_finite() {
            return Err(ValueError::Scalar);
        }
        Ok(Self(value))
    }
}
checked_integer!(EuclideanSteps, u8, "u8", as_u8, |v: u8| (1..=32)
    .contains(&v));
checked_integer!(EuclideanRotation, u8, "u8", as_u8, |v: u8| v <= 31);
checked_integer!(EuclideanPulses, u8, "u8", as_u8, |v: u8| v <= 32);
checked_integer!(KeyboardCenter, u8, "u8", as_u8, |v: u8| v <= 127);

/// Maximum valid state of the SID oscillator's 23-bit noise LFSR (`0x7F_FFFF`).
pub const SID_NOISE_SEED_MAX: u32 = 0x7F_FFFF;

checked_integer!(SidSeed, u32, "u32", as_u32, |v: u32| (1
    ..=SID_NOISE_SEED_MAX)
    .contains(&v));

/// A register value outside the SID chip or driver table's domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("SID register value outside its supported range")]
pub struct SidRegisterRange;

macro_rules! sid_register {
    ($name:ident,$raw:ty,$wire:literal,$get:ident,$min:literal,$max:literal,$default:literal) => {
        #[doc = concat!("Validated ", stringify!($name), " value.")]
        #[must_use]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = $wire, into = $wire)]
        pub struct $name($raw);
        impl $name {
            /// Power-on value used by a newly authored oscillator.
            pub const DEFAULT: Self = Self($default);
            pub const fn $get(self) -> $raw {
                self.0
            }
        }
        impl TryFrom<$raw> for $name {
            type Error = SidRegisterRange;
            fn try_from(value: $raw) -> Result<Self, Self::Error> {
                if ($min..=$max).contains(&value) {
                    Ok(Self(value))
                } else {
                    Err(SidRegisterRange)
                }
            }
        }
        impl From<$name> for $raw {
            fn from(v: $name) -> Self {
                v.0
            }
        }
    };
}
sid_register!(SidFrequencyRegister, u32, "u32", as_u32, 0, 65535, 0);
sid_register!(SidPulseWidthRegister, u32, "u32", as_u32, 0, 4095, 2048);
sid_register!(SidSequenceLength, u8, "u8", as_u8, 0, 16, 0);
sid_register!(SidSequenceRate, u8, "u8", as_u8, 1, 16, 1);
sid_register!(SidWaveformMask, u8, "u8", as_u8, 0, 15, 0);
sid_register!(SidFrequencyMask, u32, "u32", as_u32, 0, 65535, 0);
crate::snapshot_storage::scalar!(SidFrequencyRegister);
crate::snapshot_storage::scalar!(SidPulseWidthRegister);
crate::snapshot_storage::scalar!(SidSequenceLength);
crate::snapshot_storage::scalar!(SidSequenceRate);
crate::snapshot_storage::scalar!(SidWaveformMask);
crate::snapshot_storage::scalar!(SidFrequencyMask);
checked_integer!(TuringLength, u8, "u8", as_u8, |v: u8| matches!(v, 8 | 16));
// These are fixed parameter roles/counts, not globally allocated entity identities.
checked_integer!(MsegSegmentSlot, u8, "u8", as_u8, |v: u8| v < 16);
checked_integer!(MsegActiveCount, u8, "u8", as_u8, |v: u8| (1..=16)
    .contains(&v));
checked_integer!(ModalNote, u8, "u8", as_u8, |v: u8| (24..=96).contains(&v));
checked_integer!(ModalModes, u8, "u8", as_u8, |v: u8| (4..=16).contains(&v));
checked_integer!(EnsembleVoices, u8, "u8", as_u8, |v: u8| (2..=3)
    .contains(&v));
checked_integer!(ChorusVoiceCount, u32, "u32", as_u32, |v: u32| v > 0);

/// An authored compressor ratio, checked against exact decimal one before rounding.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct CompressionRatio(Ratio);
impl CompressionRatio {
    pub const fn as_ratio(self) -> Ratio {
        self.0
    }
}
impl Serialize for CompressionRatio {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}
impl TryFrom<Ratio> for CompressionRatio {
    type Error = ValueError;
    fn try_from(value: Ratio) -> Result<Self, Self::Error> {
        if !value.as_f32().is_finite() || value.as_f32() < 1.0 {
            return Err(ValueError::Range);
        }
        Ok(Self(value))
    }
}
impl<'de> Deserialize<'de> for CompressionRatio {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
        let text = raw.get().trim();
        if super::decimal::compare_integer(text, b"1").map_err(de::Error::custom)?
            == std::cmp::Ordering::Less
        {
            return Err(de::Error::custom(ValueError::Range));
        }
        let value = parse_scalar(text).map_err(de::Error::custom)?;
        let ratio = Ratio::new(value).map_err(|_| de::Error::custom(ValueError::Range))?;
        Self::try_from(ratio).map_err(de::Error::custom)
    }
}
