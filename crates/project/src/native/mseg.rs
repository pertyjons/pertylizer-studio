//! Multi-segment envelopes.
use super::*;

definition!(MsegSegment {
    time: AuthoredSeconds,
    level: UnitValue,
    curve: CurveShape
});

/// Sixteen predefined node-local parameter addresses indexed by array position.
/// Inactive sustain/loop addresses and inverted loops are valid authored intent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[must_use]
pub struct MsegDefinition {
    active_count: MsegActiveCount,
    sustain_segment: MsegSegmentSlot,
    loop_start: MsegSegmentSlot,
    loop_end: MsegSegmentSlot,
    loop_enabled: bool,
    time_scale: TimeMultiplier,
    segments: [MsegSegment; 16],
}
impl MsegDefinition {
    pub fn new(
        active_count: MsegActiveCount,
        sustain_segment: MsegSegmentSlot,
        loop_start: MsegSegmentSlot,
        loop_end: MsegSegmentSlot,
        loop_enabled: bool,
        time_scale: TimeMultiplier,
        segments: [MsegSegment; 16],
    ) -> Self {
        Self {
            active_count,
            sustain_segment,
            loop_start,
            loop_end,
            loop_enabled,
            time_scale,
            segments,
        }
    }
    pub const fn active_count(&self) -> MsegActiveCount {
        self.active_count
    }
    pub const fn sustain_segment(&self) -> MsegSegmentSlot {
        self.sustain_segment
    }
    pub const fn loop_start(&self) -> MsegSegmentSlot {
        self.loop_start
    }
    pub const fn loop_end(&self) -> MsegSegmentSlot {
        self.loop_end
    }
    pub const fn loop_enabled(&self) -> bool {
        self.loop_enabled
    }
    pub const fn time_scale(&self) -> TimeMultiplier {
        self.time_scale
    }
    pub const fn segments(&self) -> &[MsegSegment; 16] {
        &self.segments
    }
}
