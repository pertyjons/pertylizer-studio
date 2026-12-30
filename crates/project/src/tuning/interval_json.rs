//! Preserve the tagged interval shape without Serde's untyped content buffer.
use super::{ScaleCents, ScaleInterval};
use perty_core::units::Cents;
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, Visitor},
};
use std::{fmt, num::NonZeroU32};

/// The old internally tagged reader narrows integer tokens directly and floating
/// tokens through f64. Keep the active JSON feature combination's semantics
/// rather than switching this field to the native scalar leaf's decimal policy.
/// Since serde_json 1.0.152, both bare -0 and serialized floating -0.0 retain
/// their negative sign in every feature combination.
#[must_use]
struct BufferedCents(ScaleCents);
impl<'de> Deserialize<'de> for BufferedCents {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
        let text = raw.get().trim();
        // Number's private map representation must never turn a caller-supplied
        // object into a numeric leaf. RawValue retains the actual JSON token.
        if !matches!(text.as_bytes().first(), Some(b'-' | b'0'..=b'9')) {
            return Err(de::Error::custom("expected a numeric cents token"));
        }
        let number: serde_json::Number = serde_json::from_str(text).map_err(de::Error::custom)?;
        let raw_cents = if let Some(value) = number.as_u64() {
            f32::deserialize(de::value::U64Deserializer::<D::Error>::new(value))?
        } else if text != "-0"
            && let Some(value) = number.as_i64()
        {
            f32::deserialize(de::value::I64Deserializer::<D::Error>::new(value))?
        } else {
            floating_cents::<D::Error>(text)?
        };
        let cents = Cents::new(raw_cents)
            .map_err(|_| de::Error::custom(super::TuningError::NonFiniteCents))?;
        ScaleCents::try_from(cents)
            .map(Self)
            .map_err(de::Error::custom)
    }
}
fn floating_cents<E: de::Error>(text: &str) -> Result<f32, E> {
    // Typed f64 decoding bypasses arbitrary_precision's private number map and
    // uses the same selected JSON float parser as the old untyped buffer.
    let value: f64 = serde_json::from_str(text).map_err(E::custom)?;
    f32::deserialize(de::value::F64Deserializer::<E>::new(value))
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "snake_case")]
enum Field {
    Kind,
    Value,
    Numerator,
    Denominator,
}
fn unique<'de, T: Deserialize<'de>, A: MapAccess<'de>>(
    map: &mut A,
    slot: &mut Option<T>,
    name: &'static str,
) -> Result<(), A::Error> {
    if slot.is_some() {
        return Err(de::Error::duplicate_field(name));
    }
    *slot = Some(map.next_value()?);
    Ok(())
}
struct IntervalVisitor;
impl<'de> Visitor<'de> for IntervalVisitor {
    type Value = ScaleInterval;
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a tagged scale interval object")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut kind: Option<String> = None;
        let mut value: Option<BufferedCents> = None;
        let mut numerator: Option<NonZeroU32> = None;
        let mut denominator: Option<NonZeroU32> = None;
        while let Some(field) = map.next_key()? {
            match field {
                Field::Kind => unique(&mut map, &mut kind, "kind")?,
                Field::Value => unique(&mut map, &mut value, "value")?,
                Field::Numerator => unique(&mut map, &mut numerator, "numerator")?,
                Field::Denominator => unique(&mut map, &mut denominator, "denominator")?,
            }
        }
        match kind
            .as_deref()
            .ok_or_else(|| de::Error::missing_field("kind"))?
        {
            "cents" => {
                for (present, name) in [
                    (numerator.is_some(), "numerator"),
                    (denominator.is_some(), "denominator"),
                ] {
                    if present {
                        return Err(de::Error::unknown_field(name, &["kind", "value"]));
                    }
                }
                Ok(ScaleInterval::Cents {
                    value: value.ok_or_else(|| de::Error::missing_field("value"))?.0,
                })
            }
            "ratio" => {
                if value.is_some() {
                    return Err(de::Error::unknown_field(
                        "value",
                        &["kind", "numerator", "denominator"],
                    ));
                }
                Ok(ScaleInterval::Ratio {
                    numerator: numerator.ok_or_else(|| de::Error::missing_field("numerator"))?,
                    denominator: denominator
                        .ok_or_else(|| de::Error::missing_field("denominator"))?,
                })
            }
            other => Err(de::Error::unknown_variant(other, &["cents", "ratio"])),
        }
    }
}
impl<'de> Deserialize<'de> for ScaleInterval {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(IntervalVisitor)
    }
}
