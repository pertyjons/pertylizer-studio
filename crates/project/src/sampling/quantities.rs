//! Sample positions, unit values, gain and tuning.
use super::*;

/// Offset in source frames, never an engine/session sample timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct SampleFrame(pub(super) u64);

impl SampleFrame {
    pub const fn new(frame: u64) -> Self {
        Self(frame)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Duration in source frames; zero is meaningful for loop crossfading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct SampleFrameLength(pub(super) u64);

impl SampleFrameLength {
    pub const fn new(frames: u64) -> Self {
        Self(frames)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Strict authored normalized magnitude with canonical positive zero. Native
/// JSON decimal bounds are checked exactly before floating-point conversion;
/// nonzero values that underflow to binary32 zero refuse. Ordinary in-range
/// binary32 rounding is allowed. Deserialization uses native JSON number text.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct UnitValue(NormalizedValue);

impl Serialize for UnitValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}

impl TryFrom<f32> for UnitValue {
    type Error = SamplingError;
    fn try_from(raw: f32) -> Result<Self, Self::Error> {
        if !raw.is_finite() || !(0.0..=1.0).contains(&raw) {
            return Err(SamplingError::InvalidUnitValue);
        }
        // Signed zero has one authored unit-value representation. This is a
        // declared unit-value policy, separate from bit-preserving PCM storage.
        let canonical = if raw == 0.0 { 0.0 } else { raw };
        NormalizedValue::new(canonical)
            .map(Self)
            .map_err(|_| SamplingError::InvalidUnitValue)
    }
}

impl UnitValue {
    pub const MIN: Self = Self(NormalizedValue::MIN);
    pub const MAX: Self = Self(NormalizedValue::MAX);
    pub const fn as_normalized(self) -> NormalizedValue {
        self.0
    }
}

impl<'de> Deserialize<'de> for UnitValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
        let text = raw.get().trim();
        match classify_unit_decimal(text).map_err(de::Error::custom)? {
            UnitDecimal::Zero => return Ok(Self::MIN),
            UnitDecimal::One => return Ok(Self::MAX),
            UnitDecimal::Interior => {}
        }
        let narrowed: f32 = text
            .parse()
            .map_err(|_| de::Error::custom(SamplingError::InvalidUnitValue))?;
        if narrowed == 0.0 {
            return Err(de::Error::custom(SamplingError::InvalidUnitValue));
        }
        Self::try_from(narrowed).map_err(de::Error::custom)
    }
}

enum UnitDecimal {
    Zero,
    One,
    Interior,
}

/// Classify a validated JSON number lexeme against exact decimal zero and one.
/// Coefficient/exponent inspection needs no big-number allocation. Saturating
/// i128 exponents dominate any possible in-memory mantissa length, so enormous
/// exponents cannot wrap into a different classification.
fn classify_unit_decimal(text: &str) -> Result<UnitDecimal, SamplingError> {
    let (negative, unsigned) = if let Some(rest) = text.strip_prefix('-') {
        (true, rest)
    } else {
        (false, text)
    };
    if !unsigned.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return Err(SamplingError::InvalidUnitValue);
    }
    let (mantissa, exponent) = unsigned
        .split_once('e')
        .or_else(|| unsigned.split_once('E'))
        .unwrap_or((unsigned, "0"));
    let integer_digits = i128::try_from(mantissa.find('.').unwrap_or(mantissa.len()))
        .map_err(|_| SamplingError::InvalidUnitValue)?;
    let mut leading_zeroes = 0_i128;
    let mut first = None;
    let mut nonzero_tail = false;
    for byte in mantissa.bytes() {
        if byte == b'.' {
            continue;
        }
        if !byte.is_ascii_digit() {
            return Err(SamplingError::InvalidUnitValue);
        }
        if first.is_none() {
            // A string's in-memory length is far below i128::MAX.
            if byte == b'0' {
                leading_zeroes += 1;
            } else {
                first = Some(byte);
            }
        } else if byte != b'0' {
            nonzero_tail = true;
        }
    }
    let Some(first) = first else {
        return Ok(UnitDecimal::Zero);
    };
    if negative {
        return Err(SamplingError::InvalidUnitValue);
    }
    let (negative_exponent, digits) = if let Some(rest) = exponent.strip_prefix('-') {
        (true, rest)
    } else {
        (false, exponent.strip_prefix('+').unwrap_or(exponent))
    };
    let mut power = 0_i128;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            return Err(SamplingError::InvalidUnitValue);
        }
        power = power
            .saturating_mul(10)
            .saturating_add(i128::from(byte - b'0'));
    }
    if negative_exponent {
        power = -power;
    }
    let leading_power = power
        .saturating_add(integer_digits)
        .saturating_sub(leading_zeroes)
        .saturating_sub(1);
    if leading_power < 0 {
        return Ok(UnitDecimal::Interior);
    }
    if leading_power == 0 && first == b'1' && !nonzero_tail {
        return Ok(UnitDecimal::One);
    }
    Err(SamplingError::InvalidUnitValue)
}

/// Velocity magnitude, distinct from arbitrary normalized authoring controls.
///
/// ```compile_fail
/// use perty_core::midi::MidiNote;
/// use perty_project::{identity::SampleMapId, sampling::{SampleMap, UnitValue, ZoneSelection}};
/// let map = SampleMap::new(SampleMapId::try_from(1).unwrap(), String::new(), ZoneSelection::FirstMatch, vec![]).unwrap();
/// map.select_zone(MidiNote::C4, UnitValue::MAX);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct SampleVelocity(UnitValue);

impl SampleVelocity {
    pub const MIN: Self = Self(UnitValue::MIN);
    pub const MAX: Self = Self(UnitValue::MAX);
    pub const fn new(value: UnitValue) -> Self {
        Self(value)
    }
    pub const fn as_unit(self) -> UnitValue {
        self.0
    }
}

/// Finite authored gain retaining its binary32 sign, including zero.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct ZoneGain(Gain);

impl Serialize for ZoneGain {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}

impl PartialEq for ZoneGain {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_f32().to_bits() == other.0.as_f32().to_bits()
    }
}

impl Eq for ZoneGain {}

impl TryFrom<Gain> for ZoneGain {
    type Error = SamplingError;
    fn try_from(value: Gain) -> Result<Self, Self::Error> {
        if !value.as_f32().is_finite() {
            return Err(SamplingError::NonFiniteGain);
        }
        Ok(Self(value))
    }
}

impl ZoneGain {
    pub const fn as_gain(self) -> Gain {
        self.0
    }
}

impl<'de> Deserialize<'de> for ZoneGain {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = f32::deserialize(deserializer)?;
        let gain = Gain::new(raw).map_err(|_| de::Error::custom(SamplingError::NonFiniteGain))?;
        Self::try_from(gain).map_err(de::Error::custom)
    }
}

/// Finite authored cents retaining its binary32 sign, including zero.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct ZoneFineTune(Cents);

impl Serialize for ZoneFineTune {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}

impl PartialEq for ZoneFineTune {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_f32().to_bits() == other.0.as_f32().to_bits()
    }
}

impl Eq for ZoneFineTune {}

impl TryFrom<Cents> for ZoneFineTune {
    type Error = SamplingError;
    fn try_from(value: Cents) -> Result<Self, Self::Error> {
        if !value.as_f32().is_finite() {
            return Err(SamplingError::NonFiniteFineTune);
        }
        Ok(Self(value))
    }
}

impl ZoneFineTune {
    pub const fn as_cents(self) -> Cents {
        self.0
    }
}

impl<'de> Deserialize<'de> for ZoneFineTune {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = f32::deserialize(deserializer)?;
        let cents =
            Cents::new(raw).map_err(|_| de::Error::custom(SamplingError::NonFiniteFineTune))?;
        Self::try_from(cents).map_err(de::Error::custom)
    }
}
