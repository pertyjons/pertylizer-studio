//! Tracks, sends and buses.
use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackPerformanceMix {
    pub volume: UnitValue,
    pub pan: Pan,
    pub mute: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackSendBinding {
    pub target: BusId,
    pub level: UnitValue,
    pub pre_fader: bool,
    pub enabled: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackMetadata {
    pub name: String,
    pub description: String,
    pub color: ProjectColor,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstrumentTrack {
    pub id: TrackId,
    pub metadata: TrackMetadata,
    #[serde(deserialize_with = "required_option")]
    pub instrument: Option<InstrumentId>,
    pub mix: TrackPerformanceMix,
    pub sends: Vec<TrackSendBinding>,
    pub automation: Vec<TrackAutomationLane>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationTrack {
    pub id: TrackId,
    pub metadata: TrackMetadata,
    pub enabled: bool,
    #[serde(deserialize_with = "required_option")]
    pub target: Option<TargetOwner>,
    pub automation: Vec<TrackAutomationLane>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Track {
    Instrument(InstrumentTrack),
    Automation(AutomationTrack),
}
impl Track {
    pub const fn id(&self) -> TrackId {
        match self {
            Self::Instrument(track) => track.id,
            Self::Automation(track) => track.id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReturnSend {
    pub target: BusId,
    pub level: UnitValue,
    pub enabled: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReturnBus {
    pub id: BusId,
    pub metadata: TrackMetadata,
    pub mix: TrackPerformanceMix,
    pub effects: GraphDefinition,
    pub effect_order: Vec<crate::identity::NodeId>,
    pub sends: Vec<ReturnSend>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MasterBus {
    pub id: BusId,
    pub volume: LinearGain,
    pub effects: GraphDefinition,
    pub effect_order: Vec<crate::identity::NodeId>,
}
