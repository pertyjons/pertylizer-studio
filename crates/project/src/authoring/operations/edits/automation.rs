use super::*;
use crate::{
    automation::{ProjectAutomationLane, TrackAutomationLane},
    timeline::ClipLane,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum LaneRef<'a> {
    Project(&'a ProjectAutomationLane),
    Track(&'a TrackAutomationLane),
    Relative(&'a ClipLane),
}
pub(super) fn find_lane(
    data: &ProjectCandidate,
    id: AutomationLaneId,
) -> Option<(AutomationLaneOwner, LaneRef<'_>)> {
    if let Some(lane) = data.automation.iter().find(|l| l.id == id) {
        return Some((AutomationLaneOwner::Project, LaneRef::Project(lane)));
    }
    for track in &data.tracks {
        if let Some(lane) = track_lanes(track).iter().find(|l| l.id == id) {
            return Some((AutomationLaneOwner::Track(track.id()), LaneRef::Track(lane)));
        }
    }
    for pattern in &data.patterns {
        if let Some(lane) = pattern.automation.iter().find(|l| l.id == id) {
            return Some((
                AutomationLaneOwner::Pattern(pattern.id),
                LaneRef::Relative(lane),
            ));
        }
    }
    for clip in &data.automation_clips {
        if let Some(lane) = clip.lanes.iter().find(|l| l.id == id) {
            return Some((AutomationLaneOwner::Clip(clip.id), LaneRef::Relative(lane)));
        }
    }
    None
}
fn require_lane(
    data: &ProjectCandidate,
    owner: AutomationLaneOwner,
    id: AutomationLaneId,
) -> Result<(), EditError> {
    if find_lane(data, id).is_none_or(|(actual, _)| actual != owner) {
        return Err(EditError::Missing(EntityIdentity::of(id)));
    }
    Ok(())
}
fn resolve_track(
    base: &ProjectDocument,
    tracks: &[Option<TrackId>],
    track: TrackTarget,
) -> Result<TrackId, EditError> {
    match track {
        TrackTarget::Existing(id) => {
            require_track(base.data(), id)?;
            Ok(id)
        }
        TrackTarget::CreatedBy(position) => tracks
            .get(position.get())
            .copied()
            .flatten()
            .ok_or(EditError::TrackDependency),
    }
}
fn owner(
    candidate: &ProjectCandidate,
    base: &ProjectDocument,
    draft: &AutomationLaneDraft,
    tracks: &[Option<TrackId>],
) -> Result<AutomationLaneOwner, EditError> {
    Ok(match draft {
        AutomationLaneDraft::Project { target, .. } => {
            routing::require_target(base.data(), &target.owner)?;
            AutomationLaneOwner::Project
        }
        AutomationLaneDraft::Track { track, target, .. } => {
            let id = resolve_track(base, tracks, *track)?;
            let selected = require_track(candidate, id)?;
            match target {
                TrackLaneTarget::Absolute(target) => {
                    routing::require_target(base.data(), &target.owner)?
                }
                TrackLaneTarget::ThisTarget(_) => {
                    if !matches!(selected, Track::Automation(_)) {
                        return Err(EditError::Missing(EntityIdentity::of(id)));
                    }
                }
            }
            AutomationLaneOwner::Track(id)
        }
        AutomationLaneDraft::Pattern {
            pattern, target, ..
        } => {
            let original = base
                .data()
                .patterns
                .iter()
                .find(|p| p.id == *pattern)
                .ok_or(EditError::Missing(EntityIdentity::of(*pattern)))?;
            if matches!(target, RelativeTarget::ThisTarget(_)) {
                return Err(EditError::Invalid(
                    "pattern automation cannot use an automation-track ThisTarget",
                ));
            }
            require_slot(target, &original.node_slots)?;
            AutomationLaneOwner::Pattern(*pattern)
        }
        AutomationLaneDraft::Clip { clip, target, .. } => {
            let original = base
                .data()
                .automation_clips
                .iter()
                .find(|c| c.id == *clip)
                .ok_or(EditError::Missing(EntityIdentity::of(*clip)))?;
            require_slot(target, &original.node_slots)?;
            AutomationLaneOwner::Clip(*clip)
        }
    })
}
fn require_slot(
    target: &RelativeTarget,
    slots: &[crate::timeline::NodeBindingSlot],
) -> Result<(), EditError> {
    if let RelativeTarget::Node { slot, .. } = target
        && !slots.iter().any(|s| s.id == *slot)
    {
        return Err(EditError::Missing(EntityIdentity::of(*slot)));
    }
    Ok(())
}
pub(super) fn apply(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    edit: AutomationEdit,
    tracks: &[Option<TrackId>],
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let (existing, draft) = match edit {
        AutomationEdit::Create(draft) => (None, draft),
        AutomationEdit::Update { lane, draft } => (Some(lane), draft),
        AutomationEdit::CreateSlot(draft) => {
            return node_slots::create(candidate, base, batch, draft, created, touched);
        }
        AutomationEdit::BindSlot {
            placement,
            slot,
            node,
        } => return node_slots::bind(candidate, base, placement, slot, node, touched),
        AutomationEdit::DeleteSlot { pattern, slot } => {
            return node_slots::delete(candidate, base, pattern, slot, touched);
        }
    };
    let selected_owner = owner(candidate, base, &draft, tracks)?;
    let id = if let Some(id) = existing {
        require_lane(base.data(), selected_owner, id)?;
        require_lane(candidate, selected_owner, id)?;
        id
    } else {
        batch.allocate()?
    };
    match draft {
        AutomationLaneDraft::Project { target, points } => {
            let lane = ProjectAutomationLane { id, target, points };
            if let Some(current) = candidate.automation.iter_mut().find(|l| l.id == id) {
                *current = lane;
            } else {
                candidate.automation.push(lane);
            }
        }
        AutomationLaneDraft::Track { target, points, .. } => {
            let AutomationLaneOwner::Track(track) = selected_owner else {
                return Err(EditError::Invalid(
                    "track automation owner was not resolved",
                ));
            };
            let lane = TrackAutomationLane { id, target, points };
            let lanes = track_lanes_mut(candidate, track)?;
            if let Some(current) = lanes.iter_mut().find(|l| l.id == id) {
                *current = lane;
            } else {
                lanes.push(lane);
            }
        }
        AutomationLaneDraft::Pattern {
            pattern,
            target,
            points,
        } => {
            let lanes = &mut candidate
                .patterns
                .iter_mut()
                .find(|p| p.id == pattern)
                .ok_or(EditError::Missing(EntityIdentity::of(pattern)))?
                .automation;
            let lane = ClipLane { id, target, points };
            if let Some(current) = lanes.iter_mut().find(|l| l.id == id) {
                *current = lane;
            } else {
                lanes.push(lane);
            }
        }
        AutomationLaneDraft::Clip {
            clip,
            target,
            points,
        } => {
            let lanes = &mut candidate
                .automation_clips
                .iter_mut()
                .find(|c| c.id == clip)
                .ok_or(EditError::Missing(EntityIdentity::of(clip)))?
                .lanes;
            let lane = ClipLane { id, target, points };
            if let Some(current) = lanes.iter_mut().find(|l| l.id == id) {
                *current = lane;
            } else {
                lanes.push(lane);
            }
        }
    }
    if existing.is_none() {
        created.push(EntityIdentity::of(id));
    }
    touch_owner(selected_owner, touched);
    touched.insert(EditedEntity::Lane(id));
    Ok(())
}
pub(super) fn delete(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    owner: AutomationLaneOwner,
    lane: AutomationLaneId,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    require_lane(base.data(), owner, lane)?;
    require_lane(candidate, owner, lane)?;
    match owner {
        AutomationLaneOwner::Project => candidate.automation.retain(|l| l.id != lane),
        AutomationLaneOwner::Track(track) => {
            track_lanes_mut(candidate, track)?.retain(|l| l.id != lane)
        }
        AutomationLaneOwner::Pattern(pattern) => candidate
            .patterns
            .iter_mut()
            .find(|p| p.id == pattern)
            .ok_or(EditError::Missing(EntityIdentity::of(pattern)))?
            .automation
            .retain(|l| l.id != lane),
        AutomationLaneOwner::Clip(clip) => candidate
            .automation_clips
            .iter_mut()
            .find(|c| c.id == clip)
            .ok_or(EditError::Missing(EntityIdentity::of(clip)))?
            .lanes
            .retain(|l| l.id != lane),
    }
    touch_owner(owner, touched);
    touched.insert(EditedEntity::Lane(lane));
    Ok(())
}
fn track_lanes_mut(
    data: &mut ProjectCandidate,
    id: TrackId,
) -> Result<&mut Vec<TrackAutomationLane>, EditError> {
    match data
        .tracks
        .iter_mut()
        .find(|t| t.id() == id)
        .ok_or(EditError::Missing(EntityIdentity::of(id)))?
    {
        Track::Instrument(track) => Ok(&mut track.automation),
        Track::Automation(track) => Ok(&mut track.automation),
    }
}
fn touch_owner(owner: AutomationLaneOwner, touched: &mut BTreeSet<EditedEntity>) {
    match owner {
        AutomationLaneOwner::Project => {}
        AutomationLaneOwner::Track(id) => {
            touched.insert(EditedEntity::Track(id));
        }
        AutomationLaneOwner::Pattern(id) => {
            touched.insert(EditedEntity::Pattern(id));
        }
        AutomationLaneOwner::Clip(id) => {
            touched.insert(EditedEntity::Clip(id));
        }
    }
}
