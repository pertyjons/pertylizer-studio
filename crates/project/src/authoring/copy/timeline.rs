//! Timeline sections prepared from one captured source, without publication authority.

use super::{CopyContext, CopyModelBindings, CopyModelError, graph::owned};
use crate::{
    automation::{
        AbsoluteTarget, AutomationPoint, ProjectAutomationLane, TargetOwner, TrackAutomationLane,
        TrackLaneTarget,
    },
    document::{
        AutomationTrack, InstrumentTrack, Track, TrackMetadata, TrackPerformanceMix,
        TrackSendBinding,
    },
    identity::EntityKind,
    identity_table::EntityIdentity,
    patterns::Pattern,
    timeline::{AutomationClip, AutomationPlacement, NodeBinding, PatternPlacement, Placement},
};
use std::collections::BTreeSet;

mod relative;
use relative::{copy_clip, copy_pattern};

/// Plain combined destination sections. Attach these and the plan allocation to
/// one whole candidate, then check custody and validate before publication.
#[derive(Debug)]
#[must_use]
pub struct CopiedTimeline {
    pub patterns: Vec<Pattern>,
    pub automation_clips: Vec<AutomationClip>,
    pub tracks: Vec<Track>,
    pub placements: Vec<Placement>,
    pub automation: Vec<ProjectAutomationLane>,
}
impl CopyContext {
    pub fn copy_timeline(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedTimeline, CopyModelError> {
        bindings.check_plan(self)?;
        let source = self.source.project()?.data();
        let generated = CopiedTimeline {
            patterns: source
                .patterns
                .iter()
                .filter(|p| self.closure.contains(p.id))
                .map(|p| copy_pattern(self, bindings, p))
                .collect::<Result<_, _>>()?,
            automation_clips: source
                .automation_clips
                .iter()
                .filter(|p| self.closure.contains(p.id))
                .map(|p| copy_clip(self, p))
                .collect::<Result<_, _>>()?,
            tracks: source
                .tracks
                .iter()
                .filter(|t| self.closure.contains(t.id()))
                .map(|t| copy_track(self, bindings, t))
                .collect::<Result<_, _>>()?,
            placements: source
                .placements
                .iter()
                .filter(|p| self.closure.contains(p.id()))
                .map(|p| copy_placement(self, bindings, p))
                .collect::<Result<_, _>>()?,
            automation: source
                .automation
                .iter()
                .filter(|l| self.closure.contains(l.id))
                .map(|l| {
                    let ProjectAutomationLane { id, target, points } = l;
                    Ok(ProjectAutomationLane {
                        id: owned(self, *id)?,
                        target: absolute(bindings, target)?,
                        points: copy_points(points),
                    })
                })
                .collect::<Result<_, CopyModelError>>()?,
        };
        verify_coverage(self, &generated)?;
        let destination = self.destination.document().data();
        let mut patterns: Vec<_> = destination
            .patterns
            .iter()
            .cloned()
            .chain(generated.patterns)
            .collect();
        patterns.sort_by_key(|p| p.id);
        let mut automation_clips: Vec<_> = destination
            .automation_clips
            .iter()
            .cloned()
            .chain(generated.automation_clips)
            .collect();
        automation_clips.sort_by_key(|p| p.id);
        Ok(CopiedTimeline {
            patterns,
            automation_clips,
            tracks: destination
                .tracks
                .iter()
                .cloned()
                .chain(generated.tracks)
                .collect(),
            placements: destination
                .placements
                .iter()
                .cloned()
                .chain(generated.placements)
                .collect(),
            automation: destination
                .automation
                .iter()
                .cloned()
                .chain(generated.automation)
                .collect(),
        })
    }
}
pub(super) fn target_owner(
    bindings: &CopyModelBindings<'_>,
    source: &TargetOwner,
) -> Result<TargetOwner, CopyModelError> {
    let refs = bindings.references();
    Ok(match source {
        TargetOwner::Track(id) => TargetOwner::Track(refs.required(*id)?),
        TargetOwner::Channel(id) => TargetOwner::Channel(refs.required(*id)?),
        TargetOwner::Instance(id) => TargetOwner::Instance(refs.required(*id)?),
        TargetOwner::Patch(id) => TargetOwner::Patch(refs.required(*id)?),
        TargetOwner::Bus(id) => TargetOwner::Bus(refs.required(*id)?),
        TargetOwner::Node(id) => TargetOwner::Node(refs.required(*id)?),
    })
}
fn absolute(
    bindings: &CopyModelBindings<'_>,
    source: &AbsoluteTarget,
) -> Result<AbsoluteTarget, CopyModelError> {
    let AbsoluteTarget { owner, parameter } = source;
    Ok(AbsoluteTarget {
        owner: target_owner(bindings, owner)?,
        parameter: parameter.clone(),
    })
}
fn track_lane(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    lane: &TrackAutomationLane,
) -> Result<TrackAutomationLane, CopyModelError> {
    let TrackAutomationLane { id, target, points } = lane;
    Ok(TrackAutomationLane {
        id: owned(plan, *id)?,
        target: match target {
            TrackLaneTarget::Absolute(target) => {
                TrackLaneTarget::Absolute(absolute(bindings, target)?)
            }
            TrackLaneTarget::ThisTarget(key) => TrackLaneTarget::ThisTarget(key.clone()),
        },
        points: copy_points(points),
    })
}
fn copy_track(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    source: &Track,
) -> Result<Track, CopyModelError> {
    let lanes = |lanes: &[TrackAutomationLane]| {
        lanes
            .iter()
            .map(|l| track_lane(plan, bindings, l))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(match source {
        Track::Instrument(source) => {
            let InstrumentTrack {
                id,
                metadata,
                instrument,
                mix,
                sends,
                automation,
            } = source;
            let TrackPerformanceMix {
                volume: _,
                pan: _,
                mute: _,
            } = mix;
            classify_metadata(metadata);
            Track::Instrument(InstrumentTrack {
                id: owned(plan, *id)?,
                metadata: metadata.clone(),
                instrument: instrument
                    .map(|id| bindings.references().required(id))
                    .transpose()?,
                mix: mix.clone(),
                sends: sends
                    .iter()
                    .map(|send| {
                        let TrackSendBinding {
                            target,
                            level,
                            pre_fader,
                            enabled,
                        } = send;
                        Ok(TrackSendBinding {
                            target: bindings.references().required(*target)?,
                            level: *level,
                            pre_fader: *pre_fader,
                            enabled: *enabled,
                        })
                    })
                    .collect::<Result<_, CopyModelError>>()?,
                automation: lanes(automation)?,
            })
        }
        Track::Automation(source) => {
            let AutomationTrack {
                id,
                metadata,
                enabled,
                target,
                automation,
            } = source;
            classify_metadata(metadata);
            Track::Automation(AutomationTrack {
                id: owned(plan, *id)?,
                metadata: metadata.clone(),
                enabled: *enabled,
                target: target
                    .as_ref()
                    .map(|target| target_owner(bindings, target))
                    .transpose()?,
                automation: lanes(automation)?,
            })
        }
    })
}
fn classify_metadata(source: &TrackMetadata) {
    let TrackMetadata {
        name: _,
        description: _,
        color: _,
    } = source;
}
fn node_bindings(
    bindings: &CopyModelBindings<'_>,
    source: &[NodeBinding],
) -> Result<Vec<NodeBinding>, CopyModelError> {
    source
        .iter()
        .map(|binding| {
            let NodeBinding { slot, node } = binding;
            Ok(NodeBinding {
                slot: bindings.references().required(*slot)?,
                node: node
                    .map(|id| bindings.references().required(id))
                    .transpose()?,
            })
        })
        .collect()
}
fn copy_placement(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    source: &Placement,
) -> Result<Placement, CopyModelError> {
    Ok(match source {
        Placement::Pattern(source) => {
            let PatternPlacement {
                id,
                pattern,
                track,
                start,
                length_override,
                loop_mode,
                transpose,
                gain,
                node_bindings: nodes,
            } = source;
            Placement::Pattern(PatternPlacement {
                id: owned(plan, *id)?,
                pattern: bindings.references().required(*pattern)?,
                track: bindings.references().required(*track)?,
                start: *start,
                length_override: *length_override,
                loop_mode: *loop_mode,
                transpose: *transpose,
                gain: *gain,
                node_bindings: node_bindings(bindings, nodes)?,
            })
        }
        Placement::Automation(source) => {
            let AutomationPlacement {
                id,
                clip,
                track,
                start,
                length_override,
                loop_mode,
                node_bindings: nodes,
            } = source;
            Placement::Automation(AutomationPlacement {
                id: owned(plan, *id)?,
                clip: bindings.references().required(*clip)?,
                track: bindings.references().required(*track)?,
                start: *start,
                length_override: *length_override,
                loop_mode: *loop_mode,
                node_bindings: node_bindings(bindings, nodes)?,
            })
        }
    })
}
fn timeline_kind(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::Pattern
            | EntityKind::Note
            | EntityKind::Clip
            | EntityKind::NodeBindingSlot
            | EntityKind::Track
            | EntityKind::Placement
            | EntityKind::AutomationLane
    )
}
fn verify_coverage(plan: &CopyContext, generated: &CopiedTimeline) -> Result<(), CopyModelError> {
    let mut remaining: BTreeSet<_> = plan
        .mappings()
        .filter(|(s, _)| timeline_kind(s.kind()))
        .map(|(_, d)| d)
        .collect();
    let mut actual = Vec::new();
    for p in &generated.patterns {
        actual.push(EntityIdentity::of(p.id));
        actual.extend(p.notes.iter().map(|n| EntityIdentity::of(n.id)));
        actual.extend(p.node_slots.iter().map(|s| EntityIdentity::of(s.id)));
        actual.extend(p.automation.iter().map(|l| EntityIdentity::of(l.id)));
    }
    for c in &generated.automation_clips {
        actual.push(EntityIdentity::of(c.id));
        actual.extend(c.node_slots.iter().map(|s| EntityIdentity::of(s.id)));
        actual.extend(c.lanes.iter().map(|l| EntityIdentity::of(l.id)));
    }
    for t in &generated.tracks {
        actual.push(EntityIdentity::of(t.id()));
        let lanes = match t {
            Track::Instrument(t) => &t.automation,
            Track::Automation(t) => &t.automation,
        };
        actual.extend(lanes.iter().map(|l| EntityIdentity::of(l.id)));
    }
    actual.extend(
        generated
            .placements
            .iter()
            .map(|p| EntityIdentity::of(p.id())),
    );
    actual.extend(
        generated
            .automation
            .iter()
            .map(|l| EntityIdentity::of(l.id)),
    );
    for id in actual {
        if !remaining.remove(&id) {
            return Err(CopyModelError::TimelineCoverage(id));
        }
    }
    if let Some(missing) = remaining.first() {
        return Err(CopyModelError::TimelineCoverage(*missing));
    }
    Ok(())
}

fn copy_points(points: &[AutomationPoint]) -> Vec<AutomationPoint> {
    points
        .iter()
        .map(|point| {
            let AutomationPoint { at, value, curve } = point;
            AutomationPoint {
                at: *at,
                value: *value,
                curve: *curve,
            }
        })
        .collect()
}

impl super::CopyIdentityPlan {
    pub fn copy_timeline(
        &self,
        bindings: &CopyModelBindings<'_>,
    ) -> Result<CopiedTimeline, CopyModelError> {
        self.context.copy_timeline(bindings)
    }
}
