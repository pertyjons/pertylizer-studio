//! Patches, instruments, performance settings and channel strips.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchMetadata {
    pub name: String,
    pub version: String,
    #[serde(deserialize_with = "required_option")]
    pub description: Option<String>,
    #[serde(deserialize_with = "required_option")]
    pub notes: Option<String>,
    #[serde(deserialize_with = "required_option")]
    pub author: Option<Author>,
    #[serde(deserialize_with = "required_option")]
    pub color: Option<ProjectColor>,
    pub tags: Vec<String>,
}

/// Same category meanings as existing analysis/OSC; wire adapters remain 10E work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstrumentCategory {
    Uncategorized,
    Drums,
    Bass,
    Pad,
    Lead,
    Arp,
    Keys,
    Fx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MidiChannelSelection {
    Omni {},
    Channel(MidiChannel),
}
impl MidiChannelSelection {
    /// Whether input on `channel` plays the instrument.
    #[must_use]
    pub fn accepts(self, channel: MidiChannel) -> bool {
        match self {
            Self::Omni {} => true,
            Self::Channel(selected) => selected == channel,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllocationMode {
    Polyphonic,
    Mono,
    Legato,
    Unison,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StealingStrategy {
    None,
    Oldest,
    Quietest,
    LowestPriority,
    SameNote,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Oversampling {
    One,
    Two,
    Four,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TapPosition {
    PreEffects,
    PostEffects,
    PreFader,
    PostFader,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AudioTapOwner {
    Channel(ChannelId),
    Bus(BusId),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioTap {
    pub owner: AudioTapOwner,
    pub position: TapPosition,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceSettings {
    pub midi_channel: MidiChannelSelection,
    pub key_range: KeyRange,
    pub transpose: Transpose,
    pub max_voices: VoiceLimit,
    pub allocation_mode: AllocationMode,
    pub stealing_strategy: StealingStrategy,
    pub oversampling: Oversampling,
    pub unison_detune: AuthoredCents,
    pub unison_spread: UnitValue,
    pub velocity_amp_sensitivity: UnitValue,
    pub velocity_filter_sensitivity: UnitValue,
    pub tuning: TuningSelection,
    /// Per-instrument preview intent (STATE-0062), not global keyboard octave.
    pub preview_octave: PreviewOctave,
    #[serde(deserialize_with = "required_option")]
    pub glide_override: Option<GlideTime>,
    #[serde(deserialize_with = "required_option")]
    pub sidechain: Option<AudioTap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchDefinition {
    pub id: PatchId,
    pub metadata: PatchMetadata,
    pub graph: GraphDefinition,
    pub output_trim: LinearGain,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelMix {
    pub volume: UnitValue,
    pub pan: Pan,
    pub mute: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelStrip {
    pub id: ChannelId,
    pub mix: ChannelMix,
    pub inserts: GraphDefinition,
    /// Explicit processing order; graph node declaration order has no such meaning.
    pub insert_order: Vec<crate::identity::NodeId>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstrumentInstance {
    pub id: InstrumentId,
    pub name: String,
    pub description: String,
    pub category: InstrumentCategory,
    #[serde(deserialize_with = "required_option")]
    pub color: Option<ProjectColor>,
    pub performance: PerformanceSettings,
    pub trim: LinearGain,
    pub patch: PatchDefinition,
    pub channel: ChannelStrip,
}

impl InstrumentInstance {
    /// Whether `node` is a module of the voice or one of the insert effects.
    #[must_use]
    pub fn has_module(&self, node: crate::identity::NodeId) -> bool {
        (self.patch.graph.nodes.iter())
            .chain(&self.channel.inserts.nodes)
            .any(|entry| entry.id == node)
    }

    /// Does not walk project-only entities; emitted references may name them
    /// and still require resolution in the enclosing admission context.
    pub(crate) fn walk(&self, walk: &mut DocumentWalk) {
        walk.root(self.id);
        walk.owned(self.patch.id, self.id);
        self.patch.graph.walk(self.patch.id, walk);
        walk.owned(self.channel.id, self.id);
        self.channel.inserts.walk(self.channel.id, walk);
        for id in &self.channel.insert_order {
            walk.owned_reference(
                *id,
                EntityOwner::Entity(EntityIdentity::of(self.channel.inserts.id)),
                "channel.insert_order",
            );
        }
        if let TuningSelection::Definition { tuning } = self.performance.tuning {
            walk.reference(tuning, "instrument.tuning");
        }
        if let Some(tap) = self.performance.sidechain {
            match tap.owner {
                AudioTapOwner::Channel(id) => walk.reference(id, "sidechain.channel"),
                AudioTapOwner::Bus(id) => walk.reference(id, "sidechain.bus"),
            }
        }
    }
}
