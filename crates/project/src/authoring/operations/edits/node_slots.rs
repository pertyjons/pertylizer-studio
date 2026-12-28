//! Node slots of patterns, and the modules that their placements give them.
use super::*;
use std::collections::BTreeMap;

use crate::{
    patterns::Pattern,
    timeline::{ClipLane, NodeBindingSlot},
};

fn pattern(data: &ProjectCandidate, id: PatternId) -> Result<&Pattern, EditError> {
    (data.patterns.iter())
        .find(|pattern| pattern.id == id)
        .ok_or(EditError::Missing(EntityIdentity::of(id)))
}

fn pattern_mut(data: &mut ProjectCandidate, id: PatternId) -> Result<&mut Pattern, EditError> {
    (data.patterns.iter_mut())
        .find(|pattern| pattern.id == id)
        .ok_or(EditError::Missing(EntityIdentity::of(id)))
}

fn placements_mut(
    data: &mut ProjectCandidate,
    id: PatternId,
) -> impl Iterator<Item = &mut PatternPlacement> {
    (data.placements.iter_mut()).filter_map(move |placement| match placement {
        Placement::Pattern(placement) if placement.pattern == id => Some(placement),
        _ => None,
    })
}

fn placement(data: &ProjectCandidate, id: PlacementId) -> Result<&PatternPlacement, EditError> {
    (data.placements.iter())
        .find_map(|placement| match placement {
            Placement::Pattern(placement) if placement.id == id => Some(placement),
            _ => None,
        })
        .ok_or(EditError::Missing(EntityIdentity::of(id)))
}

fn require_slot(pattern: &Pattern, slot: NodeBindingSlotId) -> Result<(), EditError> {
    (pattern.node_slots.iter())
        .any(|entry| entry.id == slot)
        .then_some(())
        .ok_or(EditError::Missing(EntityIdentity::of(slot)))
}

/// Every node slot of the patterns and automation clips.
pub(in super::super) fn all(data: &ProjectCandidate) -> BTreeSet<NodeBindingSlotId> {
    let patterns = data.patterns.iter().flat_map(|entry| &entry.node_slots);
    let clips = data
        .automation_clips
        .iter()
        .flat_map(|entry| &entry.node_slots);
    patterns.chain(clips).map(|entry| entry.id).collect()
}

/// The slots that an edit took away. A lane that still uses one refuses the
/// edit when it is complete, whatever the order of its operations.
pub(in super::super) fn removed(
    old: &ProjectCandidate,
    new: &ProjectCandidate,
) -> Vec<EntityIdentity> {
    (all(old).difference(&all(new)))
        .map(|slot| EntityIdentity::of(*slot))
        .collect()
}

/// A bound module belongs to the instrument that `track` plays. The compiler refuses
/// any other. The base check prevents guessing a node created earlier in the edit.
fn require_module(
    candidate: &ProjectCandidate,
    base: &ProjectDocument,
    track: TrackId,
    node: NodeId,
) -> Result<(), EditError> {
    let instrument = (candidate.tracks.iter())
        .find_map(|entry| match entry {
            Track::Instrument(entry) if entry.id == track => entry.instrument,
            _ => None,
        })
        .and_then(|id| candidate.instruments.iter().find(|entry| entry.id == id));
    let known = base.data().dsp_nodes().any(|entry| entry.id == node);
    (known && instrument.is_some_and(|instrument| instrument.has_module(node)))
        .then_some(())
        .ok_or(EditError::Missing(EntityIdentity::of(node)))
}

pub(super) fn create(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    draft: NodeSlotDraft,
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let NodeSlotDraft {
        pattern: id,
        name,
        bindings,
        parameter,
        points,
    } = draft;
    pattern(base.data(), id)?;
    pattern(candidate, id)?;
    let invalid =
        EditError::Invalid("a new node slot needs one binding for every placement of its pattern");
    // The base check prevents guessing a placement made earlier in the edit.
    let known: BTreeSet<_> = base.data().placements.iter().map(Placement::id).collect();
    let mut nodes = BTreeMap::new();
    for binding in bindings {
        if !known.contains(&binding.placement) {
            return Err(EditError::Missing(EntityIdentity::of(binding.placement)));
        }
        if nodes.insert(binding.placement, binding.node).is_some() {
            return Err(invalid);
        }
    }
    let clips: Vec<_> = placements_mut(candidate, id)
        .map(|clip| (clip.id, clip.track))
        .collect();
    if clips.len() != nodes.len() || clips.iter().any(|(clip, _)| !nodes.contains_key(clip)) {
        return Err(invalid);
    }
    // Clips on one track nearly always share a module.
    let modules: BTreeSet<_> = (clips.into_iter())
        .filter_map(|(clip, track)| Some((track, (*nodes.get(&clip)?)?)))
        .collect();
    for (track, node) in modules {
        require_module(candidate, base, track, node)?;
    }
    let slot: NodeBindingSlotId = batch.allocate()?;
    let lane: AutomationLaneId = batch.allocate()?;
    for clip in placements_mut(candidate, id) {
        let node = nodes
            .remove(&clip.id)
            .ok_or(EditError::Missing(EntityIdentity::of(clip.id)))?;
        clip.node_bindings.push(NodeBinding { slot, node });
        touched.insert(EditedEntity::Placement(clip.id));
    }
    let pattern = pattern_mut(candidate, id)?;
    pattern.node_slots.push(NodeBindingSlot { id: slot, name });
    pattern.automation.push(ClipLane {
        id: lane,
        target: RelativeTarget::Node { slot, parameter },
        points,
    });
    created.extend([EntityIdentity::of(slot), EntityIdentity::of(lane)]);
    touched.extend([EditedEntity::Pattern(id), EditedEntity::Lane(lane)]);
    Ok(())
}

pub(super) fn bind(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    id: PlacementId,
    slot: NodeBindingSlotId,
    node: Option<NodeId>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    require_slot(
        pattern(base.data(), placement(base.data(), id)?.pattern)?,
        slot,
    )?;
    let track = placement(candidate, id)?.track;
    if let Some(node) = node {
        require_module(candidate, base, track, node)?;
    }
    let source = placement(candidate, id)?.pattern;
    let binding = placements_mut(candidate, source)
        .find(|placement| placement.id == id)
        .and_then(|placement| (placement.node_bindings.iter_mut()).find(|b| b.slot == slot))
        .ok_or(EditError::Missing(EntityIdentity::of(slot)))?;
    binding.node = node;
    touched.insert(EditedEntity::Placement(id));
    Ok(())
}

pub(super) fn delete(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    id: PatternId,
    slot: NodeBindingSlotId,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    require_slot(pattern(base.data(), id)?, slot)?;
    let pattern = pattern_mut(candidate, id)?;
    require_slot(pattern, slot)?;
    pattern.node_slots.retain(|entry| entry.id != slot);
    for placement in placements_mut(candidate, id) {
        placement
            .node_bindings
            .retain(|binding| binding.slot != slot);
        touched.insert(EditedEntity::Placement(placement.id));
    }
    touched.insert(EditedEntity::Pattern(id));
    Ok(())
}
