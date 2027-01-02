//! Authored tempo, meter, sections and transport loop; no runtime clock cache.
//! Native ramps explicitly interpolate period under ADR-0049. This module
//! validates declarations only; it performs no sample-time conversion.

use std::num::NonZeroU16;

use serde::{Deserialize, Serialize};
use thiserror::Error;

mod bars;
pub use bars::{SongBar, SongBars, SongPlace};

use crate::{
    automation::SongTick, document::DocumentWalk, identity::SectionId, schema::required_option,
    values::ProjectColor,
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(into = "f64")]
#[must_use]
pub struct TempoBpm(f64);
impl<'de> Deserialize<'de> for TempoBpm {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<serde_json::value::RawValue>::deserialize(deserializer)?;
        // Native binary64 values use the original JSON number lexeme. The
        // feature-dependent fast JSON float parser need not round-trip f64.
        let value = raw.get().parse::<f64>().map_err(serde::de::Error::custom)?;
        Self::try_from(value).map_err(serde::de::Error::custom)
    }
}
impl TempoBpm {
    pub const fn as_f64(self) -> f64 {
        self.0
    }
    /// The tempo on a ramp to `end`, where `part` goes from zero to one. The length of a
    /// beat changes evenly, not the tempo number.
    pub fn on_ramp(self, end: Self, part: f64) -> Result<Self, TransportError> {
        let (first, last) = (60.0 / self.0, 60.0 / end.0);
        let weighted = first * (1.0 - part) + last * part;
        // The exact period lies in this interval. Sound Core bounds its rounding likewise.
        Self::try_from(60.0 / weighted.clamp(first.min(last), first.max(last)))
    }
}
impl TryFrom<f64> for TempoBpm {
    type Error = TransportError;
    fn try_from(value: f64) -> Result<Self, Self::Error> {
        if !value.is_finite() || value <= 0.0 || !(60.0 / value).is_finite() {
            return Err(TransportError::Tempo);
        }
        Ok(Self(value))
    }
}
impl From<TempoBpm> for f64 {
    fn from(value: TempoBpm) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// Shape of the outgoing segment: this change toward the next. A trailing
/// LinearPeriod holds constant. Period (60 / BPM), not BPM, interpolates linearly.
pub enum TempoShape {
    Step,
    LinearPeriod,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempoChange {
    pub at: SongTick,
    pub bpm: TempoBpm,
    pub shape: TempoShape,
}

macro_rules! meter_unit {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(transparent)]
        #[must_use]
        pub struct $name(NonZeroU16);
        impl $name {
            pub const fn as_u16(self) -> u16 {
                self.0.get()
            }
        }
        impl TryFrom<u16> for $name {
            type Error = TransportError;
            fn try_from(value: u16) -> Result<Self, Self::Error> {
                NonZeroU16::new(value)
                    .map(Self)
                    .ok_or(TransportError::Meter)
            }
        }
    };
}
meter_unit!(BeatsPerBar);
meter_unit!(BeatDenominator);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meter {
    pub numerator: BeatsPerBar,
    pub denominator: BeatDenominator,
}
impl Meter {
    pub const FOUR_FOUR: Self = {
        let four = NonZeroU16::MIN.saturating_add(3);
        Self {
            numerator: BeatsPerBar(four),
            denominator: BeatDenominator(four),
        }
    };
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeterChange {
    pub at: SongTick,
    pub meter: Meter,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransportLoop {
    pub start: SongTick,
    pub end: SongTick,
    pub enabled: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    Intro,
    Verse,
    PreChorus,
    Chorus,
    Bridge,
    Break,
    Solo,
    Outro,
    Custom,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub id: SectionId,
    pub name: String,
    pub kind: SectionKind,
    pub start: SongTick,
    pub length: SectionLength,
    pub color: ProjectColor,
}
impl Section {
    /// The first tick after the section.
    pub fn end(&self) -> SongTick {
        // A document refuses a section that ends later than this can count.
        SongTick::new(self.start.as_u64().saturating_add(self.length.as_u64()))
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transport {
    pub default_tempo: TempoBpm,
    pub tempo_changes: Vec<TempoChange>,
    pub default_meter: Meter,
    pub meter_changes: Vec<MeterChange>,
    #[serde(deserialize_with = "required_option")]
    pub loop_region: Option<TransportLoop>,
    pub sections: Vec<Section>,
}
impl Transport {
    /// The tempo at the start of the song. A change at tick zero replaces the default.
    pub fn start_tempo(&self) -> TempoBpm {
        self.tempo_changes
            .first()
            .filter(|change| change.at.as_u64() == 0)
            .map_or(self.default_tempo, |change| change.bpm)
    }
    /// Every tempo of the song in order. The first one is at the start.
    #[must_use]
    pub fn tempo_points(&self) -> Vec<TempoChange> {
        let mut points = self.tempo_changes.clone();
        if points.first().is_none_or(|first| first.at.as_u64() != 0) {
            let start = TempoChange {
                at: SongTick::new(0),
                bpm: self.default_tempo,
                shape: TempoShape::Step,
            };
            points.insert(0, start);
        }
        points
    }
    /// Takes what [`Self::tempo_points`] gives. False unless only the first one is
    /// at the start.
    pub(crate) fn set_tempo_points(&mut self, mut points: Vec<TempoChange>) -> bool {
        let starts = |point: &TempoChange| point.at.as_u64() == 0;
        let Some(first) = points.first().filter(|first| starts(first)) else {
            return false;
        };
        if points.get(1).is_some_and(starts) {
            return false;
        }
        self.default_tempo = first.bpm;
        if first.shape == TempoShape::Step {
            // The default says the same.
            points.remove(0);
        }
        self.tempo_changes = points;
        true
    }
    /// Every meter of the song in order. The first one is at the start.
    #[must_use]
    pub fn meter_points(&self) -> Vec<MeterChange> {
        let mut points = self.meter_changes.clone();
        if points.first().is_none_or(|first| first.at.as_u64() != 0) {
            let start = MeterChange {
                at: SongTick::new(0),
                meter: self.default_meter,
            };
            points.insert(0, start);
        }
        points
    }
    /// Takes what [`Self::meter_points`] gives. False unless only the first one is at the
    /// start.
    pub(crate) fn set_meter_points(&mut self, mut points: Vec<MeterChange>) -> bool {
        let starts = |point: &MeterChange| point.at.as_u64() == 0;
        if !points.first().is_some_and(starts) || points.get(1).is_some_and(starts) {
            return false;
        }
        self.default_meter = points.remove(0).meter;
        self.meter_changes = points;
        true
    }
    /// The bars that the meters make.
    pub fn bars(&self) -> SongBars {
        SongBars::new(self.default_meter, &self.meter_changes)
    }
    /// Whether beats and bars fall at the same times. Sections and the loop do not count.
    pub fn same_time(&self, other: &Self) -> bool {
        self.default_tempo == other.default_tempo
            && self.tempo_changes == other.tempo_changes
            && self.default_meter == other.default_meter
            && self.meter_changes == other.meter_changes
    }
    pub(crate) fn set_start_tempo(&mut self, tempo: TempoBpm) {
        self.default_tempo = tempo;
        if let Some(change) = self.tempo_changes.first_mut()
            && change.at.as_u64() == 0
        {
            change.bpm = tempo;
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TransportError {
    #[error("tempo must be finite and positive with a finite period")]
    Tempo,
    #[error("meter numerator and denominator must be positive")]
    Meter,
    #[error("tempo and meter changes must each be strictly ordered")]
    ChangeOrder,
    #[error("loop end must follow its start, including disabled loops")]
    LoopOrder,
    #[error("section end exceeds absolute musical time")]
    SectionOverflow,
    #[error("arrangement section length must be positive")]
    ZeroSectionLength,
}
impl Transport {
    pub(crate) fn canonicalize(&mut self) {
        // Stable sort retains source ordering/multiplicity at equal starts.
        self.sections.sort_by_key(|section| section.start);
    }
    pub(crate) fn walk(&self, walk: &mut DocumentWalk) {
        for section in &self.sections {
            walk.root(section.id);
        }
    }
    pub fn validate_structure(&self) -> Result<(), TransportError> {
        if self
            .tempo_changes
            .windows(2)
            .any(|pair| pair[0].at >= pair[1].at)
            || self
                .meter_changes
                .windows(2)
                .any(|pair| pair[0].at >= pair[1].at)
        {
            return Err(TransportError::ChangeOrder);
        }
        if self
            .loop_region
            .is_some_and(|region| region.start >= region.end)
        {
            return Err(TransportError::LoopOrder);
        }
        for section in &self.sections {
            if section
                .start
                .as_u64()
                .checked_add(section.length.as_u64())
                .is_none()
            {
                return Err(TransportError::SectionOverflow);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct SectionLength(std::num::NonZeroU64);
impl SectionLength {
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}
impl TryFrom<u64> for SectionLength {
    type Error = TransportError;
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        std::num::NonZeroU64::new(value)
            .map(Self)
            .ok_or(TransportError::ZeroSectionLength)
    }
}

/// Derived declaration, not a current clock or serialized runtime cache.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempoSegment {
    pub start: SongTick,
    pub end: Option<SongTick>,
    pub initial: TempoBpm,
    pub final_tempo: TempoBpm,
    pub shape: TempoShape,
}
impl crate::document::ProjectDocument {
    /// Select an outgoing tempo segment without evaluating sample time. Before
    /// the first change use the baseline; a change at zero overrides it. A final
    /// LinearPeriod has no successor and therefore holds its initial tempo.
    pub fn tempo_segment_at(&self, at: SongTick) -> TempoSegment {
        let transport = &self.data().transport;
        let changes = &transport.tempo_changes;
        let index = changes.partition_point(|change| change.at <= at);
        let next = changes.get(index);
        let Some(current) = index.checked_sub(1).and_then(|index| changes.get(index)) else {
            return TempoSegment {
                start: SongTick::new(0),
                end: next.map(|change| change.at),
                initial: transport.default_tempo,
                final_tempo: transport.default_tempo,
                shape: TempoShape::Step,
            };
        };
        let shape = if next.is_some() {
            current.shape
        } else {
            TempoShape::Step
        };
        TempoSegment {
            start: current.at,
            end: next.map(|change| change.at),
            initial: current.bpm,
            final_tempo: if shape == TempoShape::LinearPeriod {
                next.map_or(current.bpm, |change| change.bpm)
            } else {
                current.bpm
            },
            shape,
        }
    }
}
