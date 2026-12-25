//! Reusable relative automation and explicit concrete placement bindings.

#[path = "snapshot_storage/timeline.rs"]
mod snapshot_backing;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    automation::{AutomationCurve, SongTick},
    document::{DocumentWalk, Track},
    identity::{
        AutomationLaneId, ClipId, NodeBindingSlotId, NodeId, PatternId, PersistentId, PlacementId,
        TrackId,
    },
    identity_table::{EntityIdentity, EntityOwner},
    notes::{ClipTick, TickSpan},
    parameter_reference::ParameterSelector,
    patterns::{ClipLength, Pattern},
    sampling::UnitValue,
    schema::required_option,
    values::{LinearGain, Transpose},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MixParameter {
    Volume,
    Pan,
    Mute,
}

/// A relative path never embeds an instrument, track or concrete node identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RelativeTarget {
    ThisTrackPerformanceMix(MixParameter),
    /// Continuous track pitch; normalized lane values encode -48..=48 semitones.
    /// This is a performance control, distinct from the mix stage.
    ThisTrackPitch,
    ThisSourceChannelMix(MixParameter),
    ThisSourceInstanceTrim,
    ThisSourcePatchTrim,
    Node {
        slot: NodeBindingSlotId,
        parameter: ParameterSelector,
    },
    ThisTarget(ParameterSelector),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeBindingSlot {
    pub id: NodeBindingSlotId,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipPoint {
    pub at: ClipTick,
    pub value: UnitValue,
    pub curve: AutomationCurve,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipLane {
    pub id: AutomationLaneId,
    pub target: RelativeTarget,
    pub points: Vec<ClipPoint>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationClip {
    pub id: ClipId,
    pub name: String,
    pub description: String,
    pub length: ClipLength,
    pub node_slots: Vec<NodeBindingSlot>,
    pub lanes: Vec<ClipLane>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeBinding {
    pub slot: NodeBindingSlotId,
    #[serde(deserialize_with = "required_option")]
    pub node: Option<NodeId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    Clip,
    Repeat,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatternPlacement {
    pub id: PlacementId,
    pub pattern: PatternId,
    pub track: TrackId,
    pub start: SongTick,
    #[serde(deserialize_with = "required_option")]
    pub length_override: Option<TickSpan>,
    pub loop_mode: LoopMode,
    pub transpose: Transpose,
    pub gain: LinearGain,
    pub node_bindings: Vec<NodeBinding>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationPlacement {
    pub id: PlacementId,
    pub clip: ClipId,
    pub track: TrackId,
    pub start: SongTick,
    #[serde(deserialize_with = "required_option")]
    pub length_override: Option<TickSpan>,
    pub loop_mode: LoopMode,
    pub node_bindings: Vec<NodeBinding>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Placement {
    Pattern(PatternPlacement),
    Automation(AutomationPlacement),
}
impl Placement {
    pub const fn id(&self) -> PlacementId {
        match self {
            Self::Pattern(p) => p.id,
            Self::Automation(p) => p.id,
        }
    }
    pub const fn track(&self) -> TrackId {
        match self {
            Self::Pattern(p) => p.track,
            Self::Automation(p) => p.track,
        }
    }
    pub fn bindings(&self) -> &[NodeBinding] {
        match self {
            Self::Pattern(p) => &p.node_bindings,
            Self::Automation(p) => &p.node_bindings,
        }
    }
    pub(crate) fn canonicalize(&mut self) {
        match self {
            Self::Pattern(p) => p.node_bindings.sort_by_key(|binding| binding.slot),
            Self::Automation(p) => p.node_bindings.sort_by_key(|binding| binding.slot),
        }
    }
    pub(crate) fn walk(&self, walk: &mut DocumentWalk) {
        walk.root(self.id());
        walk.reference(self.track(), "placement.track");
        let owner = match self {
            Self::Pattern(p) => {
                walk.reference(p.pattern, "placement.pattern");
                EntityIdentity::of(p.pattern)
            }
            Self::Automation(p) => {
                walk.reference(p.clip, "placement.clip");
                EntityIdentity::of(p.clip)
            }
        };
        for binding in self.bindings() {
            walk.owned_reference(
                binding.slot,
                EntityOwner::Entity(owner),
                "placement.node_slot",
            );
            if let Some(node) = binding.node {
                walk.dsp_node_reference(node, "placement.node");
            }
        }
    }
    pub(crate) fn validate_structure(
        &self,
        patterns: &[Pattern],
        clips: &[AutomationClip],
        tracks: &[Track],
    ) -> Result<(), TimelineError> {
        let (slots, start, length) = match self {
            Self::Pattern(p) => {
                let source = patterns
                    .iter()
                    .find(|source| source.id == p.pattern)
                    .ok_or(TimelineError::Source)?;
                if !tracks
                    .iter()
                    .any(|track| matches!(track, Track::Instrument(track) if track.id == p.track))
                {
                    return Err(TimelineError::TrackKind);
                }
                (
                    &source.node_slots,
                    p.start,
                    p.length_override
                        .map_or(source.length.as_u64(), TickSpan::as_u64),
                )
            }
            Self::Automation(p) => {
                let source = clips
                    .iter()
                    .find(|source| source.id == p.clip)
                    .ok_or(TimelineError::Source)?;
                (
                    &source.node_slots,
                    p.start,
                    p.length_override
                        .map_or(source.length.as_u64(), TickSpan::as_u64),
                )
            }
        };
        if start.as_u64().checked_add(length).is_none() {
            return Err(TimelineError::EndOverflow);
        }
        let declared: BTreeSet<_> = slots.iter().map(|slot| slot.id).collect();
        let bound: BTreeSet<_> = self.bindings().iter().map(|binding| binding.slot).collect();
        if declared != bound || bound.len() != self.bindings().len() {
            return Err(TimelineError::Bindings);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TimelineError {
    #[error(
        "placement binding map must name every source slot exactly once, including explicit nulls"
    )]
    Bindings,
    #[error("pattern placement requires an instrument track")]
    TrackKind,
    #[error("placement source is absent")]
    Source,
    #[error("placement end exceeds absolute musical time")]
    EndOverflow,
    #[error("clip automation points must have strictly increasing positions")]
    PointOrder,
    #[error("a reusable source may own only one lane for each relative target")]
    DuplicateTarget,
    #[error("ThisTarget requires an automation-track context and cannot belong to a note pattern")]
    PatternTarget,
}

pub(crate) fn walk_relative<O: PersistentId>(
    owner: O,
    slots: &[NodeBindingSlot],
    lanes: &[ClipLane],
    walk: &mut DocumentWalk,
) {
    for slot in slots {
        walk.owned(slot.id, owner);
    }
    for lane in lanes {
        walk.owned(lane.id, owner);
        if let RelativeTarget::Node { slot, .. } = lane.target {
            walk.owned_reference(
                slot,
                EntityOwner::Entity(EntityIdentity::of(owner)),
                "clip_lane.slot",
            );
        }
    }
}
pub(crate) fn validate_lanes(lanes: &[ClipLane]) -> Result<(), TimelineError> {
    let mut targets = BTreeSet::new();
    for lane in lanes {
        if !targets.insert(&lane.target) {
            return Err(TimelineError::DuplicateTarget);
        }
        if lane.points.windows(2).any(|pair| pair[0].at >= pair[1].at) {
            return Err(TimelineError::PointOrder);
        }
    }
    Ok(())
}
impl AutomationClip {
    pub(crate) fn canonicalize(&mut self) {
        self.node_slots.sort_by_key(|slot| slot.id);
    }
    pub(crate) fn walk(&self, walk: &mut DocumentWalk) {
        walk.root(self.id);
        walk_relative(self.id, &self.node_slots, &self.lanes, walk);
    }
}

/// Semantic resolution only. Parameter-interface availability and renderability
/// remain compiler checks; this result does not authorize engine publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedClipTarget {
    TrackPitch(TrackId),
    TrackMix {
        track: TrackId,
        parameter: MixParameter,
    },
    ChannelMix {
        channel: crate::identity::ChannelId,
        parameter: MixParameter,
    },
    InstanceTrim(crate::identity::InstrumentId),
    PatchTrim(crate::identity::PatchId),
    Node {
        node: NodeId,
        parameter: ParameterSelector,
    },
    BoundTarget {
        owner: crate::automation::TargetOwner,
        parameter: ParameterSelector,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingUnavailable {
    NotInstrumentTrack,
    NoInstrument,
    NoTrackTarget,
    UnassignedNodeSlot(NodeBindingSlotId),
    DifferentSourceOwner {
        node: NodeId,
        instrument: crate::identity::InstrumentId,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipTargetResolution {
    Resolved(ResolvedClipTarget),
    Unavailable(BindingUnavailable),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BindingLookupError {
    #[error("placement does not exist in the document")]
    Placement,
    #[error("lane does not belong to the placement's source")]
    Lane,
    #[error("validated document has an inconsistent source or binding")]
    Inconsistent,
}
impl crate::document::ProjectDocument {
    /// Resolve by persistent identities and current explicit context. In
    /// particular, a track rebind never searches for a replacement node by name,
    /// ordinal position or parameter spelling.
    pub fn resolve_clip_target(
        &self,
        placement: PlacementId,
        lane: AutomationLaneId,
    ) -> Result<ClipTargetResolution, BindingLookupError> {
        let data = self.data();
        let placement = data
            .placements
            .iter()
            .find(|p| p.id() == placement)
            .ok_or(BindingLookupError::Placement)?;
        let lanes = match placement {
            Placement::Pattern(p) => {
                &data
                    .patterns
                    .iter()
                    .find(|source| source.id == p.pattern)
                    .ok_or(BindingLookupError::Inconsistent)?
                    .automation
            }
            Placement::Automation(p) => {
                &data
                    .automation_clips
                    .iter()
                    .find(|source| source.id == p.clip)
                    .ok_or(BindingLookupError::Inconsistent)?
                    .lanes
            }
        };
        let lane = lanes
            .iter()
            .find(|candidate| candidate.id == lane)
            .ok_or(BindingLookupError::Lane)?;
        let track = data
            .tracks
            .iter()
            .find(|track| track.id() == placement.track())
            .ok_or(BindingLookupError::Inconsistent)?;
        let resolved = match &lane.target {
            RelativeTarget::ThisTarget(parameter) => {
                let Track::Automation(track) = track else {
                    return Ok(ClipTargetResolution::Unavailable(
                        BindingUnavailable::NoTrackTarget,
                    ));
                };
                let Some(owner) = &track.target else {
                    return Ok(ClipTargetResolution::Unavailable(
                        BindingUnavailable::NoTrackTarget,
                    ));
                };
                ResolvedClipTarget::BoundTarget {
                    owner: owner.clone(),
                    parameter: parameter.clone(),
                }
            }
            target => {
                let Track::Instrument(track) = track else {
                    return Ok(ClipTargetResolution::Unavailable(
                        BindingUnavailable::NotInstrumentTrack,
                    ));
                };
                if let RelativeTarget::ThisTrackPerformanceMix(parameter) = target {
                    return Ok(ClipTargetResolution::Resolved(
                        ResolvedClipTarget::TrackMix {
                            track: track.id,
                            parameter: *parameter,
                        },
                    ));
                }
                if matches!(target, RelativeTarget::ThisTrackPitch) {
                    return Ok(ClipTargetResolution::Resolved(
                        ResolvedClipTarget::TrackPitch(track.id),
                    ));
                }
                let Some(instrument_id) = track.instrument else {
                    return Ok(ClipTargetResolution::Unavailable(
                        BindingUnavailable::NoInstrument,
                    ));
                };
                let instrument = data
                    .instruments
                    .iter()
                    .find(|instrument| instrument.id == instrument_id)
                    .ok_or(BindingLookupError::Inconsistent)?;
                match target {
                    RelativeTarget::ThisSourceChannelMix(parameter) => {
                        ResolvedClipTarget::ChannelMix {
                            channel: instrument.channel.id,
                            parameter: *parameter,
                        }
                    }
                    RelativeTarget::ThisSourceInstanceTrim => {
                        ResolvedClipTarget::InstanceTrim(instrument.id)
                    }
                    RelativeTarget::ThisSourcePatchTrim => {
                        ResolvedClipTarget::PatchTrim(instrument.patch.id)
                    }
                    RelativeTarget::Node { slot, parameter } => {
                        let binding = placement
                            .bindings()
                            .iter()
                            .find(|binding| binding.slot == *slot)
                            .ok_or(BindingLookupError::Inconsistent)?;
                        let Some(node) = binding.node else {
                            return Ok(ClipTargetResolution::Unavailable(
                                BindingUnavailable::UnassignedNodeSlot(*slot),
                            ));
                        };
                        if !instrument
                            .patch
                            .graph
                            .nodes
                            .iter()
                            .chain(&instrument.channel.inserts.nodes)
                            .any(|candidate| candidate.id == node)
                        {
                            return Ok(ClipTargetResolution::Unavailable(
                                BindingUnavailable::DifferentSourceOwner {
                                    node,
                                    instrument: instrument.id,
                                },
                            ));
                        }
                        ResolvedClipTarget::Node {
                            node,
                            parameter: parameter.clone(),
                        }
                    }
                    // Handled above without needing an instrument binding.
                    RelativeTarget::ThisTarget(_)
                    | RelativeTarget::ThisTrackPerformanceMix(_)
                    | RelativeTarget::ThisTrackPitch => {
                        return Err(BindingLookupError::Inconsistent);
                    }
                }
            }
        };
        Ok(ClipTargetResolution::Resolved(resolved))
    }
}
