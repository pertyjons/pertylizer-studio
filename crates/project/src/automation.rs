//! Explicit track/project automation, separate from reusable clip-relative data.

#[path = "snapshot_storage/automation.rs"]
mod snapshot_backing;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    document::DocumentWalk,
    identity::{AutomationLaneId, BusId, ChannelId, InstrumentId, NodeId, PatchId, TrackId},
    parameter_reference::ParameterSelector,
};

/// Absolute musical position at fixed 960 ticks per quarter note, never sample time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct SongTick(u64);
impl SongTick {
    pub const TICKS_PER_QUARTER: u64 = 960;
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Normalized authored automation, including the full 0..=1 boundary law.
/// Target-domain conversion belongs to the declared parameter compiler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationPoint {
    pub at: SongTick,
    pub value: crate::sampling::UnitValue,
    pub curve: AutomationCurve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationCurve {
    Step,
    Linear,
    Exponential(CurveStrength),
    SCurve,
}

/// V1's exact authored exponential strength domain; not a renderer profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "i8", into = "i8")]
#[must_use]
pub struct CurveStrength(i8);
impl CurveStrength {
    pub const fn as_i8(self) -> i8 {
        self.0
    }
}
impl TryFrom<i8> for CurveStrength {
    type Error = crate::values::ValueError;
    fn try_from(value: i8) -> Result<Self, Self::Error> {
        if value == i8::MIN {
            return Err(crate::values::ValueError::Range);
        }
        Ok(Self(value))
    }
}
impl From<CurveStrength> for i8 {
    fn from(value: CurveStrength) -> Self {
        value.0
    }
}

/// Concrete owners remain distinct even when multiple tracks share an instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TargetOwner {
    Track(TrackId),
    Channel(ChannelId),
    Instance(InstrumentId),
    Patch(PatchId),
    Bus(BusId),
    Node(NodeId),
}
impl TargetOwner {
    pub(crate) fn walk(&self, walk: &mut DocumentWalk) {
        match self {
            Self::Track(id) => walk.reference(*id, "target.track"),
            Self::Channel(id) => walk.reference(*id, "target.channel"),
            Self::Instance(id) => walk.reference(*id, "target.instance"),
            Self::Patch(id) => walk.reference(*id, "target.patch"),
            Self::Bus(id) => walk.reference(*id, "target.bus"),
            Self::Node(id) => walk.dsp_node_reference(*id, "target.node"),
        }
    }
}

/// Native descriptor availability is a compiler diagnostic; dynamic Script
/// selectors must already identify a reserved local ID in the explicit owner.
/// A missing owner never becomes permission to guess by a parameter name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AbsoluteTarget {
    pub owner: TargetOwner,
    pub parameter: ParameterSelector,
}

/// ThisTarget is relative to an automation track's explicit owner binding.
/// No concrete node or clip-owned slot is hidden in this relative path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackLaneTarget {
    Absolute(AbsoluteTarget),
    ThisTarget(ParameterSelector),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackAutomationLane {
    pub id: AutomationLaneId,
    pub target: TrackLaneTarget,
    pub points: Vec<AutomationPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectAutomationLane {
    pub id: AutomationLaneId,
    pub target: AbsoluteTarget,
    pub points: Vec<AutomationPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AutomationError {
    #[error("automation points must have strictly increasing positions")]
    PointOrder,
    #[error("ThisTarget lanes require an automation-track owner")]
    RelativeOwner,
}

pub(crate) fn validate_points(points: &[AutomationPoint]) -> Result<(), AutomationError> {
    if points.windows(2).any(|pair| pair[0].at >= pair[1].at) {
        return Err(AutomationError::PointOrder);
    }
    Ok(())
}
