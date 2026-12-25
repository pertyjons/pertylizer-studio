//! Multi-segment envelopes.
use super::*;

definition!(MsegSegment {
    slot: MsegSegmentSlot,
    time: AuthoredSeconds,
    level: UnitValue,
    curve: CurveShape
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MsegFields {
    pub(super) active_count: MsegActiveCount,
    pub(super) sustain_segment: MsegSegmentSlot,
    pub(super) loop_start: MsegSegmentSlot,
    pub(super) loop_end: MsegSegmentSlot,
    pub(super) loop_enabled: bool,
    pub(super) time_scale: TimeMultiplier,
    pub(super) segments: [MsegSegment; 16],
}
/// Sixteen predefined node-local parameter addresses, independent of storage order.
/// Inactive sustain/loop addresses and inverted loops are valid authored intent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "MsegFields", into = "MsegFields")]
#[must_use]
pub struct MsegDefinition(pub(super) MsegFields);
impl MsegDefinition {
    pub fn new(
        active_count: MsegActiveCount,
        sustain_segment: MsegSegmentSlot,
        loop_start: MsegSegmentSlot,
        loop_end: MsegSegmentSlot,
        loop_enabled: bool,
        time_scale: TimeMultiplier,
        segments: [MsegSegment; 16],
    ) -> Result<Self, NativeConfigurationError> {
        MsegFields {
            active_count,
            sustain_segment,
            loop_start,
            loop_end,
            loop_enabled,
            time_scale,
            segments,
        }
        .try_into()
    }
    pub const fn active_count(&self) -> MsegActiveCount {
        self.0.active_count
    }
    pub const fn sustain_segment(&self) -> MsegSegmentSlot {
        self.0.sustain_segment
    }
    pub const fn loop_start(&self) -> MsegSegmentSlot {
        self.0.loop_start
    }
    pub const fn loop_end(&self) -> MsegSegmentSlot {
        self.0.loop_end
    }
    pub const fn loop_enabled(&self) -> bool {
        self.0.loop_enabled
    }
    pub const fn time_scale(&self) -> TimeMultiplier {
        self.0.time_scale
    }
    pub const fn segments(&self) -> &[MsegSegment; 16] {
        &self.0.segments
    }
    pub(crate) fn copy_authoring(&self) -> Self {
        let MsegFields {
            active_count,
            sustain_segment,
            loop_start,
            loop_end,
            loop_enabled,
            time_scale,
            segments,
        } = &self.0;
        Self(MsegFields {
            active_count: clone_plain(active_count),
            sustain_segment: clone_plain(sustain_segment),
            loop_start: clone_plain(loop_start),
            loop_end: clone_plain(loop_end),
            loop_enabled: clone_plain(loop_enabled),
            time_scale: clone_plain(time_scale),
            segments: std::array::from_fn(|i| segments[i].copy_authoring()),
        })
    }
}
impl TryFrom<MsegFields> for MsegDefinition {
    type Error = NativeConfigurationError;
    fn try_from(mut fields: MsegFields) -> Result<Self, Self::Error> {
        fields.segments.sort_by_key(|s| s.slot);
        for pair in fields.segments.windows(2) {
            // windows(2) proves both positions exist; all addresses are in 0..16.
            if pair[0].slot == pair[1].slot {
                return Err(NativeConfigurationError::DuplicateMsegSlot(pair[0].slot));
            }
        }
        Ok(Self(fields))
    }
}
impl From<MsegDefinition> for MsegFields {
    fn from(value: MsegDefinition) -> Self {
        value.0
    }
}
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum NativeConfigurationError {
    #[error("MSEG repeats fixed parameter slot {0:?}")]
    DuplicateMsegSlot(MsegSegmentSlot),
}

/// Static segment parameter roles; these are not independently allocated entities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsegSegmentParameter {
    Time,
    Level,
    Curve,
}
impl MsegSegmentSlot {
    /// Construct the declared descriptor key off the audio thread.
    pub fn parameter_key(
        self,
        parameter: MsegSegmentParameter,
    ) -> Result<crate::values::ParameterKey, crate::values::ValueError> {
        let suffix = match parameter {
            MsegSegmentParameter::Time => "time",
            MsegSegmentParameter::Level => "level",
            MsegSegmentParameter::Curve => "curve",
        };
        crate::values::ParameterKey::try_from(format!("seg{}_{}", self.as_u8(), suffix))
    }
}
