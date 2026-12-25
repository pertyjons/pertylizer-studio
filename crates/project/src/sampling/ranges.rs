//! Sample regions, loops, key and velocity ranges.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RegionFields")]
#[must_use]
pub struct SampleRegion {
    start: SampleFrame,
    end: SampleFrame,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RegionFields {
    pub(super) start: SampleFrame,
    pub(super) end: SampleFrame,
}

impl TryFrom<RegionFields> for SampleRegion {
    type Error = SamplingError;
    fn try_from(value: RegionFields) -> Result<Self, Self::Error> {
        Self::new(value.start, value.end)
    }
}

impl SampleRegion {
    pub fn new(start: SampleFrame, end: SampleFrame) -> Result<Self, SamplingError> {
        if start >= end {
            return Err(SamplingError::EmptyRegion);
        }
        Ok(Self { start, end })
    }
    pub const fn start(self) -> SampleFrame {
        self.start
    }
    pub const fn end(self) -> SampleFrame {
        self.end
    }
    pub const fn length(self) -> SampleFrameLength {
        SampleFrameLength(self.end.0 - self.start.0)
    }
    pub const fn contains(self, other: Self) -> bool {
        self.start.0 <= other.start.0 && self.end.0 >= other.end.0
    }
    pub fn validate_source(self, frames: SourceFrameCount) -> Result<(), SamplingError> {
        if self.end.as_u64() > frames.as_u64() {
            return Err(SamplingError::RegionOutsideSource);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[must_use]
pub struct SampleLoop {
    region: SampleRegion,
    crossfade: SampleFrameLength,
}

impl SampleLoop {
    /// Retain authored duration even beyond the loop length. Duration is not
    /// a source read offset. A rendering consumer must qualify its crossfade
    /// law before enabling nonzero zone crossfades; V1 stores but does not read
    /// this metadata, so conversion must not silently activate a new effect.
    pub const fn new(region: SampleRegion, crossfade: SampleFrameLength) -> Self {
        Self { region, crossfade }
    }
    pub const fn region(self) -> SampleRegion {
        self.region
    }
    pub const fn crossfade(self) -> SampleFrameLength {
        self.crossfade
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "KeyRangeFields")]
#[must_use]
pub struct KeyRange {
    #[serde(with = "crate::units_serde::midi_note")]
    low: MidiNote,
    #[serde(with = "crate::units_serde::midi_note")]
    high: MidiNote,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeyRangeFields {
    #[serde(with = "crate::units_serde::midi_note")]
    pub(super) low: MidiNote,
    #[serde(with = "crate::units_serde::midi_note")]
    pub(super) high: MidiNote,
}

impl TryFrom<KeyRangeFields> for KeyRange {
    type Error = SamplingError;
    fn try_from(value: KeyRangeFields) -> Result<Self, Self::Error> {
        Self::new(value.low, value.high)
    }
}

impl KeyRange {
    pub const FULL: Self = Self {
        low: MidiNote::MIN,
        high: MidiNote::MAX,
    };
    pub fn new(low: MidiNote, high: MidiNote) -> Result<Self, SamplingError> {
        if low > high {
            return Err(SamplingError::InvertedRange);
        }
        Ok(Self { low, high })
    }
    pub const fn low(self) -> MidiNote {
        self.low
    }
    pub const fn high(self) -> MidiNote {
        self.high
    }
    pub fn holds(self, key: MidiNote) -> bool {
        key >= self.low && key <= self.high
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "VelocityFields")]
#[must_use]
pub struct VelocityRange {
    low: SampleVelocity,
    high: SampleVelocity,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VelocityFields {
    pub(super) low: SampleVelocity,
    pub(super) high: SampleVelocity,
}

impl TryFrom<VelocityFields> for VelocityRange {
    type Error = SamplingError;
    fn try_from(value: VelocityFields) -> Result<Self, Self::Error> {
        Self::new(value.low, value.high)
    }
}

impl VelocityRange {
    pub const FULL: Self = Self {
        low: SampleVelocity::MIN,
        high: SampleVelocity::MAX,
    };
    pub fn new(low: SampleVelocity, high: SampleVelocity) -> Result<Self, SamplingError> {
        if low.as_unit().as_normalized().as_f32() > high.as_unit().as_normalized().as_f32() {
            return Err(SamplingError::InvertedRange);
        }
        Ok(Self { low, high })
    }
    pub const fn low(self) -> SampleVelocity {
        self.low
    }
    pub const fn high(self) -> SampleVelocity {
        self.high
    }
    pub fn holds(self, velocity: SampleVelocity) -> bool {
        let raw = velocity.as_unit().as_normalized().as_f32();
        raw >= self.low.as_unit().as_normalized().as_f32()
            && raw <= self.high.as_unit().as_normalized().as_f32()
    }
}
