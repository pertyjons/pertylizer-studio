//! Authored scale and complete keyboard mapping, independent of prepared tables.
//!
//! Source text is inert provenance. It cannot fill missing mapping entries or
//! override the normalized authored definition at preparation/save time.

mod builtin;
pub use builtin::TuningPreset;
mod interval_json;
#[path = "snapshot_storage/tuning.rs"]
mod snapshot_backing;

use std::{cmp::Ordering, num::NonZeroU32};

use perty_core::{Cents, Hertz, MidiNote};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use crate::{
    identity::{KeyboardMappingId, PersistentId, TuningId},
    identity_table::EntityDeclaration,
};

#[derive(Debug, Clone, PartialEq, Error)]
pub enum TuningError {
    #[error("an authored cents interval must be finite")]
    NonFiniteCents,
    #[error("a reference frequency must be finite and positive")]
    InvalidReferenceFrequency,
    #[error("a scale needs at least its unison degree")]
    EmptyScale,
    #[error("the first scale degree must be unison")]
    MissingUnison,
    #[error("the scale period must be above unison")]
    InvalidPeriod,
    #[error("scale degrees must be strictly increasing below the period")]
    InvalidDegreeOrder,
    #[error("a keyboard mapping must explicitly contain 128 degrees; found {0}")]
    IncompleteMapping(usize),
    #[error("absent tuning provenance must be null, not an empty source wrapper")]
    EmptyProvenance,
    #[error("tuning {tuning} and its owned keyboard mapping {mapping} reuse one ordinal")]
    IdentityOverlap {
        tuning: TuningId,
        mapping: KeyboardMappingId,
    },
    #[error("the authored tuning cannot prepare a usable frequency for key {key}")]
    UnusableFrequency { key: MidiNote },
}

/// Finite authored cents, retaining the shared musical unit.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ScaleCents(Cents);

impl ScaleCents {
    pub const fn as_cents(self) -> Cents {
        self.0
    }
}

impl Serialize for ScaleCents {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}

impl TryFrom<Cents> for ScaleCents {
    type Error = TuningError;

    fn try_from(value: Cents) -> Result<Self, Self::Error> {
        if !value.as_f32().is_finite() {
            return Err(TuningError::NonFiniteCents);
        }
        Ok(Self(value))
    }
}

impl<'de> Deserialize<'de> for ScaleCents {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = f32::deserialize(deserializer)?;
        let cents = Cents::new(raw).map_err(|_| de::Error::custom(TuningError::NonFiniteCents))?;
        Self::try_from(cents).map_err(de::Error::custom)
    }
}

/// Positive finite authored reference frequency; no silent A4 replacement.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ReferenceFrequency(Hertz);

impl ReferenceFrequency {
    pub const fn as_hertz(self) -> Hertz {
        self.0
    }
}

impl Serialize for ReferenceFrequency {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0.as_f32())
    }
}

impl TryFrom<Hertz> for ReferenceFrequency {
    type Error = TuningError;

    fn try_from(value: Hertz) -> Result<Self, Self::Error> {
        if !value.as_f32().is_finite() || value.as_f32() <= 0.0 {
            return Err(TuningError::InvalidReferenceFrequency);
        }
        Ok(Self(value))
    }
}

impl<'de> Deserialize<'de> for ReferenceFrequency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = f32::deserialize(deserializer)?;
        let hertz = Hertz::new(raw)
            .map_err(|_| de::Error::custom(TuningError::InvalidReferenceFrequency))?;
        Self::try_from(hertz).map_err(de::Error::custom)
    }
}

/// An authored scale interval: cents or an unreduced exact positive ratio.
///
/// Deserialization reads a named JSON object directly; non-JSON deserializers
/// and outer Serde content buffers are not supported. Tags must be the explicit
/// string names, not numeric variant identifiers or positional sequences.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScaleInterval {
    Cents {
        value: ScaleCents,
    },
    Ratio {
        numerator: NonZeroU32,
        denominator: NonZeroU32,
    },
}

impl ScaleInterval {
    const UNISON: Self = Self::Ratio {
        numerator: NonZeroU32::MIN,
        denominator: NonZeroU32::MIN,
    };

    fn compare(self, other: Self) -> Ordering {
        if let (
            Self::Ratio {
                numerator: left_n,
                denominator: left_d,
            },
            Self::Ratio {
                numerator: right_n,
                denominator: right_d,
            },
        ) = (self, other)
        {
            // Two u32 factors fit u64 exactly. Do not round ratios before
            // deciding authored order, including a ratio-valued period.
            return (u64::from(left_n.get()) * u64::from(right_d.get()))
                .cmp(&(u64::from(right_n.get()) * u64::from(left_d.get())));
        }
        let left = self.log2_ratio();
        let right = other.log2_ratio();
        if left == right {
            Ordering::Equal
        } else {
            left.total_cmp(&right)
        }
    }

    fn log2_ratio(self) -> f64 {
        match self {
            Self::Cents { value } => f64::from(value.as_cents().as_f32()) / 1200.0,
            Self::Ratio {
                numerator,
                denominator,
            } => libm::log2(f64::from(numerator.get()) / f64::from(denominator.get())),
        }
    }
}

/// Ordered authored degrees, beginning at unison and excluding the period.
/// Ratio pairs compare exactly; mixed/cents intervals compare in f64 logarithmic
/// space using the pinned software libm implementation, not the host library.
/// Their authored representations are retained unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ScaleFields")]
#[must_use]
pub struct ScaleDefinition {
    period: ScaleInterval,
    degrees: Vec<ScaleInterval>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScaleFields {
    period: ScaleInterval,
    degrees: Vec<ScaleInterval>,
}

impl TryFrom<ScaleFields> for ScaleDefinition {
    type Error = TuningError;

    fn try_from(value: ScaleFields) -> Result<Self, Self::Error> {
        Self::new(value.period, value.degrees)
    }
}

impl ScaleDefinition {
    pub fn new(period: ScaleInterval, degrees: Vec<ScaleInterval>) -> Result<Self, TuningError> {
        let Some(first) = degrees.first() else {
            return Err(TuningError::EmptyScale);
        };
        if first.compare(ScaleInterval::UNISON) != Ordering::Equal {
            return Err(TuningError::MissingUnison);
        }
        if period.compare(ScaleInterval::UNISON) != Ordering::Greater {
            return Err(TuningError::InvalidPeriod);
        }
        let mut previous = None;
        for degree in &degrees {
            if degree.compare(period) != Ordering::Less
                || previous.is_some_and(|previous| degree.compare(previous) != Ordering::Greater)
            {
                return Err(TuningError::InvalidDegreeOrder);
            }
            previous = Some(*degree);
        }
        Ok(Self { period, degrees })
    }

    pub const fn period(&self) -> ScaleInterval {
        self.period
    }

    pub fn degrees(&self) -> &[ScaleInterval] {
        &self.degrees
    }

    fn parts_at(&self, degree: ScaleDegree) -> Option<(i32, f64)> {
        let count = i64::try_from(self.degrees.len()).ok()?;
        // Nonempty construction proves count > 0. Keyboard degrees are i32;
        // their cycle quotient also fits i32 even with negative degrees.
        let raw = i64::from(degree.as_i32());
        let cycle = i32::try_from(raw.div_euclid(count)).ok()?;
        let within = usize::try_from(raw.rem_euclid(count)).ok()?;
        Some((cycle, self.degrees.get(within)?.log2_ratio()))
    }
}

/// Signed scale degree relative to degree zero, not an entity identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ScaleDegree(i32);

impl ScaleDegree {
    pub const fn new(degree: i32) -> Self {
        Self(degree)
    }

    pub const fn as_i32(self) -> i32 {
        self.0
    }
}

/// Total authored key-to-degree mapping. Array position is explicitly the
/// MIDI keyboard position, never persistent entity identity or display order.
/// The containing tuning owns this mapping and its distinct identity kind.
/// Unmapped/silent KBM keys cannot enter this initial total mapping; an importer
/// must refuse them rather than invent a degree or implicit completion policy.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct KeyboardMapping {
    id: KeyboardMappingId,
    degrees: [ScaleDegree; 128],
}

impl KeyboardMapping {
    pub const fn new(id: KeyboardMappingId, degrees: [ScaleDegree; 128]) -> Self {
        Self { id, degrees }
    }

    pub const fn id(&self) -> KeyboardMappingId {
        self.id
    }

    pub fn degree_at(&self, key: MidiNote) -> ScaleDegree {
        // MidiNote construction and deserialization guarantee 0..=127.
        self.degrees[usize::from(key.as_u8())]
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MappingFields {
    id: KeyboardMappingId,
    degrees: Vec<ScaleDegree>,
}

impl Serialize for KeyboardMapping {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Off-thread authoring serialization; no prepared table is involved.
        MappingFields {
            id: self.id,
            degrees: self.degrees.to_vec(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for KeyboardMapping {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = MappingFields::deserialize(deserializer)?;
        let count = fields.degrees.len();
        let degrees = fields
            .degrees
            .try_into()
            .map_err(|_| de::Error::custom(TuningError::IncompleteMapping(count)))?;
        Ok(Self::new(fields.id, degrees))
    }
}

fn required_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

/// Original text is provenance, not another authority or host file path.
/// `Some("")` deliberately retains an empty source file; absence is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ProvenanceFields")]
pub struct TuningProvenance {
    scala_text: Option<String>,
    keyboard_mapping_text: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvenanceFields {
    #[serde(deserialize_with = "required_option")]
    scala_text: Option<String>,
    #[serde(deserialize_with = "required_option")]
    keyboard_mapping_text: Option<String>,
}

impl TryFrom<ProvenanceFields> for TuningProvenance {
    type Error = TuningError;

    fn try_from(value: ProvenanceFields) -> Result<Self, Self::Error> {
        Self::new(value.scala_text, value.keyboard_mapping_text)
    }
}

impl TuningProvenance {
    pub fn new(
        scala_text: Option<String>,
        keyboard_mapping_text: Option<String>,
    ) -> Result<Self, TuningError> {
        if scala_text.is_none() && keyboard_mapping_text.is_none() {
            return Err(TuningError::EmptyProvenance);
        }
        Ok(Self {
            scala_text,
            keyboard_mapping_text,
        })
    }

    pub fn scala_text(&self) -> Option<&str> {
        self.scala_text.as_deref()
    }

    pub fn keyboard_mapping_text(&self) -> Option<&str> {
        self.keyboard_mapping_text.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TuningFields")]
#[must_use]
pub struct TuningDefinition {
    id: TuningId,
    name: String,
    scale: ScaleDefinition,
    mapping: KeyboardMapping,
    #[serde(with = "crate::units_serde::midi_note")]
    reference_key: MidiNote,
    reference_frequency: ReferenceFrequency,
    provenance: Option<TuningProvenance>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TuningFields {
    id: TuningId,
    name: String,
    scale: ScaleDefinition,
    mapping: KeyboardMapping,
    #[serde(with = "crate::units_serde::midi_note")]
    reference_key: MidiNote,
    reference_frequency: ReferenceFrequency,
    #[serde(deserialize_with = "required_option")]
    provenance: Option<TuningProvenance>,
}

impl TryFrom<TuningFields> for TuningDefinition {
    type Error = TuningError;

    fn try_from(value: TuningFields) -> Result<Self, Self::Error> {
        Self::new(
            value.id,
            value.name,
            value.scale,
            value.mapping,
            value.reference_key,
            value.reference_frequency,
            value.provenance,
        )
    }
}

impl TuningDefinition {
    pub(crate) fn copied_with_identities(
        &self,
        copied_id: TuningId,
        copied_mapping: KeyboardMappingId,
    ) -> Result<Self, TuningError> {
        let Self {
            id: _,
            name,
            scale,
            mapping,
            reference_key,
            reference_frequency,
            provenance,
        } = self;
        let ScaleDefinition {
            period: _,
            degrees: _,
        } = scale;
        let KeyboardMapping { id: _, degrees } = mapping;
        if let Some(provenance) = provenance {
            let TuningProvenance {
                scala_text: _,
                keyboard_mapping_text: _,
            } = provenance;
        }
        Self::new(
            copied_id,
            name.clone(),
            scale.clone(),
            KeyboardMapping::new(copied_mapping, *degrees),
            *reference_key,
            *reference_frequency,
            provenance.clone(),
        )
    }
    pub fn new(
        id: TuningId,
        name: String,
        scale: ScaleDefinition,
        mapping: KeyboardMapping,
        reference_key: MidiNote,
        reference_frequency: ReferenceFrequency,
        provenance: Option<TuningProvenance>,
    ) -> Result<Self, TuningError> {
        if id.ordinal() == mapping.id().ordinal() {
            return Err(TuningError::IdentityOverlap {
                tuning: id,
                mapping: mapping.id(),
            });
        }
        Ok(Self {
            id,
            name,
            scale,
            mapping,
            reference_key,
            reference_frequency,
            provenance,
        })
    }

    pub const fn id(&self) -> TuningId {
        self.id
    }

    pub const fn mapping(&self) -> &KeyboardMapping {
        &self.mapping
    }

    pub const fn scale(&self) -> &ScaleDefinition {
        &self.scale
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn reference_key(&self) -> MidiNote {
        self.reference_key
    }

    pub const fn reference_frequency(&self) -> ReferenceFrequency {
        self.reference_frequency
    }

    pub const fn provenance(&self) -> Option<&TuningProvenance> {
        self.provenance.as_ref()
    }

    /// Tuning is document-owned; its keyboard mapping belongs exclusively to it.
    /// Global census validation still checks all definitions against each other.
    pub fn identity_declarations(&self) -> [EntityDeclaration; 2] {
        let Self {
            id,
            mapping,
            name: _,
            scale: _,
            reference_key: _,
            reference_frequency: _,
            provenance: _,
        } = self;
        [
            EntityDeclaration::root(*id),
            EntityDeclaration::owned(mapping.id(), *id),
        ]
    }

    /// Derive every key or return no table. The Sound Core bridge must qualify
    /// its math/digest reproducibility before claiming cross-platform bit parity.
    pub fn derive_frequencies(&self) -> Result<DerivedTuningFrequencies, TuningError> {
        let mut frequencies = [Hertz::ZERO; 128];
        for raw in 0..=127_u8 {
            let key = MidiNote::new(raw)
                .map_err(|_| TuningError::UnusableFrequency { key: MidiNote::MIN })?; // The loop proves the validated MIDI range.
            frequencies[usize::from(raw)] = self.frequency_at(key)?;
        }
        Ok(DerivedTuningFrequencies { frequencies })
    }

    /// Derive one pitch off audio. No derived frequency is persisted; a host
    /// prepares its total runtime table separately and reports any refusal.
    pub fn frequency_at(&self, key: MidiNote) -> Result<Hertz, TuningError> {
        let failure = || TuningError::UnusableFrequency { key };
        let (target_cycle, target_interval) = self
            .scale
            .parts_at(self.mapping.degree_at(key))
            .ok_or_else(failure)?;
        let (reference_cycle, reference_interval) = self
            .scale
            .parts_at(self.mapping.degree_at(self.reference_key))
            .ok_or_else(failure)?;
        // Subtract cycles before multiplying by the period, preserving small
        // within-period intervals at a very distant authored reference degree.
        let log_ratio = (f64::from(target_cycle) - f64::from(reference_cycle))
            * self.scale.period.log2_ratio()
            + (target_interval - reference_interval);
        let hz = f64::from(self.reference_frequency.as_hertz().as_f32()) * libm::exp2(log_ratio);
        // Check the entire positive finite f32 range, including subnormals,
        // before narrowing from the derivation's f64 intermediates.
        if !hz.is_finite() || hz < f64::from(f32::from_bits(1)) || hz > f64::from(f32::MAX) {
            return Err(failure());
        }
        #[allow(clippy::cast_possible_truncation)] // Proven finite and in f32 range above.
        let hz = hz as f32;
        Hertz::new(hz).map_err(|_| failure())
    }
}

/// Instance selection is explicit; it never stores a prepared table or guesses
/// a default from collection order. ProjectDocument must validate both targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TuningSelection {
    ProjectDefault {},
    Definition { tuning: TuningId },
}

/// Disposable off-thread result, never serialized as canonical authored data.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct DerivedTuningFrequencies {
    frequencies: [Hertz; 128],
}

impl DerivedTuningFrequencies {
    pub fn frequency_at(&self, key: MidiNote) -> Hertz {
        self.frequencies[usize::from(key.as_u8())]
    }
}
