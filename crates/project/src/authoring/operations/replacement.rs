//! Song replacement is an edit within an open project, not opening a new project.
//! The reset and all supplied factories publish as one final validated candidate.
use super::*;

/// Explicit reset semantics: replace song name and transport, remove the old
/// arrangement, automation, returns and master effects. Preserve instrument
/// patches/channels, tuning, sampling and reusable Note/Mod Grids. Cross references
/// from preserved content must resolve in the final candidate or the edit refuses.
/// Editor intent belonging to removed song content is removed with that content.
#[derive(Debug, Clone, PartialEq)]
pub struct SongReset {
    pub name: String,
    pub tempo: crate::transport::TempoBpm,
    pub meter: crate::transport::Meter,
    pub master_volume: LinearGain,
}

pub(super) fn reset_song(
    candidate: &mut ProjectCandidate,
    reset: SongReset,
    touched: &mut BTreeSet<EditedEntity>,
) {
    // Register the old records before removing them. The independent audit
    // reports only actual changes, including descendants and editor references.
    let before = audit::entities(candidate);
    let removed_graphs: BTreeSet<_> = candidate.returns.iter().map(|bus| bus.effects.id).collect();
    let removed_nodes: BTreeSet<_> = candidate
        .master
        .effects
        .nodes
        .iter()
        .chain(candidate.returns.iter().flat_map(|bus| &bus.effects.nodes))
        .map(|node| node.id)
        .collect();
    candidate.metadata.name = reset.name;
    candidate.transport = crate::transport::Transport {
        default_tempo: reset.tempo,
        tempo_changes: vec![],
        default_meter: reset.meter,
        meter_changes: vec![],
        loop_region: None,
        sections: vec![],
    };
    candidate.patterns.clear();
    candidate.tracks.clear();
    candidate.placements.clear();
    candidate.automation_clips.clear();
    candidate.automation.clear();
    candidate.returns.clear();
    candidate.master.volume = reset.master_volume;
    candidate.master.effects.nodes.clear();
    candidate.master.effects.edges.clear();
    candidate.master.effects.output = None;
    candidate.master.effect_order.clear();
    candidate.editor.note_lanes.clear();
    candidate.editor.layouts.retain(|layout| {
        !layout
            .scope
            .graph()
            .is_some_and(|id| removed_graphs.contains(&id))
    });
    for layout in &mut candidate.editor.layouts {
        layout
            .nodes
            .retain(|node| !removed_nodes.contains(&node.node));
        for group in &mut layout.groups {
            group.members.retain(|node| !removed_nodes.contains(node));
            group
                .inputs
                .retain(|port| !removed_nodes.contains(&port.node));
            group
                .outputs
                .retain(|port| !removed_nodes.contains(&port.node));
        }
    }
    touched.extend(before);
}
