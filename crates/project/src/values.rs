//! Checked authored values, independent of renderer admission and GUI ranges.

#[path = "snapshot_storage/values.rs"]
mod snapshot_backing;

use perty_core::{Cents, Gain, Hertz, Milliseconds, Seconds, Semitones};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use crate::sampling::UnitValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ValueError {
    #[error("authored scalar must be a finite binary32 value; nonzero underflow is refused")]
    Scalar,
    #[error("authored value is outside its domain")]
    Range,
    #[error("semantic key must be an ASCII identifier; case and leading underscores are preserved")]
    Key,
    #[error("project seed must be a canonical unsigned decimal u64 string")]
    Seed,
}

pub(crate) fn scalar<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
    parse_scalar(raw.get()).map_err(de::Error::custom)
}

pub fn parse_scalar(text: &str) -> Result<f32, ValueError> {
    let text = text.trim();
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    if !unsigned.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return Err(ValueError::Scalar);
    }
    let mantissa = unsigned.split(['e', 'E']).next().unwrap_or(unsigned);
    if !mantissa.bytes().any(|b| matches!(b, b'1'..=b'9')) {
        return Ok(if text.starts_with('-') { -0.0 } else { 0.0 });
    }
    let value: f32 = text.parse().map_err(|_| ValueError::Scalar)?;
    if !value.is_finite() || value == 0.0 {
        return Err(ValueError::Scalar);
    }
    Ok(value)
}

macro_rules! scalar_unit {
    ($name:ident, $unit:ty, $accessor:ident, $valid:expr, $canonical_zero:expr) => {
        #[derive(Debug, Clone, Copy)]
        #[must_use]
        pub struct $name($unit);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn $accessor(self) -> $unit {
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
                let raw = value.as_f32();
                if !raw.is_finite() || !($valid)(raw) {
                    return Err(ValueError::Range);
                }
                Ok(Self(if $canonical_zero && raw == 0.0 {
                    <$unit>::new(0.0).map_err(|_| ValueError::Range)?
                } else {
                    value
                }))
            }
        }
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.0.as_f32().to_bits() == other.0.as_f32().to_bits()
            }
        }
        impl Eq for $name {}
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = scalar(deserializer)?;
                if !($valid)(raw) {
                    return Err(de::Error::custom(ValueError::Range));
                }
                let unit = <$unit>::new(raw).map_err(|_| de::Error::custom(ValueError::Range))?;
                Self::try_from(unit).map_err(de::Error::custom)
            }
        }
    };
}

pub(crate) use scalar_unit;

// Canonical physical values do not inherit a renderer's finite host ceilings.
// Volumes/trims are nonnegative and use canonical positive zero. Signed
// zone gain remains a distinct, explicitly phase-inverting sampling concept.
scalar_unit!(LinearGain, Gain, as_gain, |v: f32| v >= 0.0, true);
scalar_unit!(AuthoredCents, Cents, as_cents, |_: f32| true, false);
scalar_unit!(Transpose, Semitones, as_semitones, |_: f32| true, false);
scalar_unit!(GlideTime, Seconds, as_seconds, |v: f32| v >= 0.0, true);
scalar_unit!(Frequency, Hertz, as_hertz, |v: f32| v > 0.0, false);
scalar_unit!(PitchOffset, Semitones, as_semitones, |_: f32| true, false);
scalar_unit!(
    NoteTime,
    Milliseconds,
    as_milliseconds,
    |v: f32| v >= 0.0,
    true
);
scalar_unit!(ModulationRate, Hertz, as_hertz, |v: f32| v >= 0.0, true);

/// Strict bipolar authoring value. Exact JSON magnitude validation precedes
/// binary32 rounding, using the same decimal boundary law as UnitValue.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct Pan(f32);

impl Pan {
    pub const CENTER: Self = Self(0.0);
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
fn checked_bipolar(value: f32) -> Result<f32, ValueError> {
    if !value.is_finite() || !(-1.0..=1.0).contains(&value) {
        return Err(ValueError::Range);
    }
    Ok(if value == 0.0 { 0.0 } else { value })
}
fn deserialize_bipolar<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
    let text = raw.get().trim();
    let magnitude: UnitValue =
        serde_json::from_str(text.strip_prefix('-').unwrap_or(text)).map_err(de::Error::custom)?;
    let value = magnitude.as_normalized().as_f32();
    checked_bipolar(if text.starts_with('-') { -value } else { value }).map_err(de::Error::custom)
}
impl TryFrom<f32> for Pan {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        checked_bipolar(value).map(Self)
    }
}
impl<'de> Deserialize<'de> for Pan {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_bipolar(deserializer).map(Self)
    }
}

/// Modulation attenuverter magnitude, distinct from stereo balance/pan.
///
/// ```compile_fail
/// use perty_project::values::{BipolarAmount, Pan};
/// let fm_amount: BipolarAmount = Pan::CENTER;
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct BipolarAmount(perty_core::BipolarValue);
impl BipolarAmount {
    /// No modulation.
    pub const ZERO: Self = Self(perty_core::BipolarValue::CENTER);
    pub const fn as_bipolar(self) -> perty_core::BipolarValue {
        self.0
    }
}
impl Serialize for BipolarAmount {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}
impl TryFrom<f32> for BipolarAmount {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        let raw = checked_bipolar(value)?;
        perty_core::BipolarValue::new(raw)
            .map(Self)
            .map_err(|_| ValueError::Range)
    }
}
impl<'de> Deserialize<'de> for BipolarAmount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(deserialize_bipolar(deserializer)?).map_err(de::Error::custom)
    }
}

macro_rules! key {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
        #[serde(try_from = "String")]
        #[must_use]
        pub struct $name(String);
        crate::snapshot_storage::tuple!($name);
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }
        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl TryFrom<String> for $name {
            type Error = ValueError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                if !value
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                    || !value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    return Err(ValueError::Key);
                }
                Ok(Self(value))
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}
key!(PortKey);
key!(ParameterKey);

/// Optional project seed is persisted; Application instance/revision tokens are not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProjectSeed(u64);
impl ProjectSeed {
    /// The seed of a project that names none. Any number serves, because the identity of
    /// each note and node makes its draws differ.
    pub const DEFAULT: Self = Self(1);

    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}
impl Serialize for ProjectSeed {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}
impl<'de> Deserialize<'de> for ProjectSeed {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text.is_empty()
            || (text.len() > 1 && text.starts_with('0'))
            || !text.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(de::Error::custom(ValueError::Seed));
        }
        text.parse()
            .map(Self)
            .map_err(|_| de::Error::custom(ValueError::Seed))
    }
}

/// Common RGBA authoring representation for formerly different V1 color shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ProjectColor([u8; 4]);
impl ProjectColor {
    pub const fn new(rgba: [u8; 4]) -> Self {
        Self(rgba)
    }
    pub const fn as_rgba(self) -> [u8; 4] {
        self.0
    }
}

macro_rules! positive_count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(transparent)]
        #[must_use]
        pub struct $name(std::num::NonZeroU32);
        crate::snapshot_storage::scalar!($name);
        impl $name {
            pub const fn as_u32(self) -> u32 {
                self.0.get()
            }
        }
        impl TryFrom<u32> for $name {
            type Error = ValueError;
            fn try_from(value: u32) -> Result<Self, Self::Error> {
                std::num::NonZeroU32::new(value)
                    .map(Self)
                    .ok_or(ValueError::Range)
            }
        }
    };
}
positive_count!(VoiceLimit);
positive_count!(UnisonVoiceCount);

/// Authored per-instrument preview offset, distinct from the global keyboard preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct PreviewOctave(i32);
impl PreviewOctave {
    pub const fn new(value: i32) -> Self {
        Self(value)
    }
    pub const fn as_i32(self) -> i32 {
        self.0
    }
}

/// Finite authoring-canvas coordinate; not a window or render-cache position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct CanvasCoordinate(f32);
impl CanvasCoordinate {
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
impl TryFrom<f32> for CanvasCoordinate {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if !value.is_finite() {
            return Err(ValueError::Scalar);
        }
        Ok(Self(if value == 0.0 { 0.0 } else { value }))
    }
}
impl<'de> Deserialize<'de> for CanvasCoordinate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(scalar(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct ViewZoom(f32);
impl ViewZoom {
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
impl TryFrom<f32> for ViewZoom {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if !value.is_finite() || value <= 0.0 {
            return Err(ValueError::Range);
        }
        Ok(Self(value))
    }
}
impl<'de> Deserialize<'de> for ViewZoom {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(scalar(deserializer)?).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod key_serialization_tests;
