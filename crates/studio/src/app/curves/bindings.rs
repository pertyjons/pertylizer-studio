//! The modules that the clips of a pattern give its node slots. A module is never
//! matched by its name or position, only by what other clips already chose.
use super::{
    targets::{hears, inserts, module, supports},
    *,
};
use crate::views::patch::PatchNames;
use perty_project::{
    authoring::operations::{AutomationEdit, TrackEdit},
    document::{InstrumentInstance, Track},
    identity::{InstrumentId, NodeBindingSlotId, NodeId},
    patterns::Pattern,
    timeline::{NodeBinding, PatternPlacement, RelativeTarget},
};
use std::collections::BTreeSet;

pub(super) fn clips(
    data: &ProjectCandidate,
    id: PatternId,
) -> impl Iterator<Item = &PatternPlacement> {
    data.placements
        .iter()
        .filter_map(move |placement| match placement {
            Placement::Pattern(clip) if clip.pattern == id => Some(clip),
            _ => None,
        })
}

/// The instrument that `track` plays.
pub(in crate::app) fn instrument(
    data: &ProjectCandidate,
    track: TrackId,
) -> Option<&InstrumentInstance> {
    let id = data.tracks.iter().find_map(|entry| match entry {
        Track::Instrument(entry) if entry.id == track => entry.instrument,
        _ => None,
    })?;
    data.instruments.iter().find(|entry| entry.id == id)
}

fn pattern(data: &ProjectCandidate, id: PatternId) -> Result<&Pattern, Error> {
    (data.patterns.iter())
        .find(|pattern| pattern.id == id)
        .ok_or_else(|| "Pattern removed".into())
}

/// The module of `instrument` that a clip binds to `slot`.
fn own(
    clip: &PatternPlacement,
    slot: NodeBindingSlotId,
    instrument: &InstrumentInstance,
) -> Option<NodeId> {
    (clip.node_bindings.iter())
        .find(|binding| binding.slot == slot)
        .and_then(|binding| binding.node)
        .filter(|node| instrument.has_module(*node))
}

/// What the clips of the pattern that play `instrument` bind to the slot, if it is one
/// and the same module.
fn agreed(
    data: &ProjectCandidate,
    id: PatternId,
    slot: NodeBindingSlotId,
    instrument: &InstrumentInstance,
) -> Option<NodeId> {
    let nodes: BTreeSet<_> = clips(data, id)
        .filter(|clip| {
            self::instrument(data, clip.track).is_some_and(|entry| entry.id == instrument.id)
        })
        .filter_map(|clip| own(clip, slot, instrument))
        .collect();
    let [node] = Vec::from_iter(nodes)[..] else {
        return None;
    };
    Some(node)
}

/// What a new clip on `track` binds. `copied` is the clip that it is a copy of.
pub(in crate::app) fn placed(
    data: &ProjectCandidate,
    id: PatternId,
    track: TrackId,
    copied: Option<&PatternPlacement>,
) -> Result<Vec<NodeBinding>, Error> {
    let instrument = instrument(data, track);
    let bindings = pattern(data, id)?.node_slots.iter().map(|slot| {
        let node = instrument.and_then(|instrument| {
            copied
                .and_then(|clip| own(clip, slot.id, instrument))
                .or_else(|| agreed(data, id, slot.id, instrument))
        });
        NodeBinding {
            slot: slot.id,
            node,
        }
    });
    Ok(bindings.collect())
}

/// The bindings that change when `clip` gets `to` as its instrument. A module that has no
/// known counterpart stays, so that moving the clip back restores it.
pub(in crate::app) fn moved(
    data: &ProjectCandidate,
    clip: &PatternPlacement,
    to: Option<InstrumentId>,
) -> Vec<Op> {
    let Some(to) = to.and_then(|id| data.instruments.iter().find(|entry| entry.id == id)) else {
        return Vec::new();
    };
    // On the same instrument a clip keeps what was chosen for it, also when that is open.
    let from = clips(data, clip.pattern)
        .find(|entry| entry.id == clip.id)
        .and_then(|entry| instrument(data, entry.track));
    if from.is_some_and(|from| from.id == to.id) {
        return Vec::new();
    }
    (clip.node_bindings.iter())
        .filter(|binding| binding.node.is_none_or(|node| !to.has_module(node)))
        .filter_map(|binding| {
            let node = agreed(data, clip.pattern, binding.slot, to)?;
            Some(bind(clip.id, binding.slot, Some(node)))
        })
        .collect()
}

/// Gives a track another instrument, and its clips the modules known there.
pub(in crate::app) fn instrumented(
    snapshot: &ProjectSnapshot,
    track: TrackId,
    instrument: Option<InstrumentId>,
) -> Vec<Op> {
    let data = snapshot.document().data();
    let mut ops = vec![Op::Track(TrackEdit::BindInstrument { track, instrument })];
    for entry in &data.placements {
        if let Placement::Pattern(clip) = entry
            && clip.track == track
        {
            ops.extend(moved(data, clip, instrument));
        }
    }
    ops
}

pub(in crate::app) fn bind(
    placement: PlacementId,
    slot: NodeBindingSlotId,
    node: Option<NodeId>,
) -> Op {
    Op::Automation(AutomationEdit::BindSlot {
        placement,
        slot,
        node,
    })
}

/// Why the arrangement cannot play the clips that `chosen` picks, or nothing.
pub(in crate::app) fn missing(
    snapshot: &ProjectSnapshot,
    chosen: impl Fn(&PatternPlacement) -> bool,
) -> String {
    let data = snapshot.document().data();
    for entry in &data.placements {
        let Placement::Pattern(clip) = entry else {
            continue;
        };
        if !chosen(clip) {
            continue;
        }
        let Some(pattern) = data.patterns.iter().find(|entry| entry.id == clip.pattern) else {
            continue;
        };
        let owner = instrument(data, clip.track);
        let plays = |target: &RelativeTarget| {
            let RelativeTarget::Node { parameter, .. } = target else {
                return true;
            };
            let bound = module(target, &clip.node_bindings);
            let node = owner.zip(bound).and_then(|(owner, id)| {
                owner
                    .patch
                    .graph
                    .node(id)
                    .or_else(|| owner.channel.inserts.node(id))
            });
            // A module that cannot be read cannot play either.
            node.is_some_and(|node| supports(&node.definition, parameter).unwrap_or(false))
        };
        let open = pattern.node_slots.iter().find(|slot| {
            pattern.automation.iter().any(|lane| {
                let first = lane.points.first().map(|point| point.at);
                matches!(lane.target, RelativeTarget::Node { slot: used, .. } if used == slot.id)
                    && hears(clip.length_override, pattern.length, first)
                    && !plays(&lane.target)
            })
        });
        if let Some(slot) = open {
            let advice = if owner.is_some() {
                "Choose one under Automation in the clip's Inspector"
            } else {
                "Its track has no instrument"
            };
            return format!(
                "Placement {} has no module for {}, so the arrangement plays without that automation. {advice}",
                clip.id.as_u64(),
                slot.name
            );
        }
    }
    String::new()
}

/// The modules that can play every lane of the slot, by the names that Studio shows.
pub(in crate::app) fn modules(
    pattern: &Pattern,
    slot: NodeBindingSlotId,
    instrument: &InstrumentInstance,
) -> Result<Vec<(NodeId, String)>, Error> {
    let asked: Vec<_> = (pattern.automation.iter())
        .filter_map(|lane| match &lane.target {
            RelativeTarget::Node {
                slot: used,
                parameter,
            } if *used == slot => Some(parameter),
            _ => None,
        })
        .collect();
    let graph = &instrument.patch.graph;
    let inserts = inserts(instrument);
    let names = PatchNames::for_patch(graph, inserts.iter().copied())?;
    let mut found = Vec::new();
    for node in graph.nodes.iter().chain(inserts) {
        let mut plays = true;
        for parameter in &asked {
            plays &= supports(&node.definition, parameter)?;
        }
        if plays {
            found.push((node.id, names.module(node.id)?.to_owned()));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
