//! Validates Mod Grids and counts what they add to the graph.
use super::*;

/// The nodes and edges that Mod Grids add, their parameter modulations included.
#[derive(Clone, Copy, Default)]
pub(in super::super) struct ModGridSize {
    pub(in super::super) nodes: usize,
    pub(in super::super) edges: usize,
}

pub(super) fn target_slot_count(
    snapshot: &ProjectSnapshot,
    target: &ModGridTarget,
    assigned_track: Option<TrackId>,
) -> Lowered<usize> {
    let data = snapshot.document().data();
    match target {
        ModGridTarget::Absolute(abs) => match &abs.owner {
            TargetOwner::Channel(ch_id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                if !matches!(key.as_str(), "volume" | "pan" | "mute") {
                    return Err(unknown_parameter(&abs.parameter));
                }
                let is_mute = key.as_str() == "mute";
                let mut count = 1usize;
                if let Some(inst) = data.instruments.iter().find(|i| i.channel.id == *ch_id) {
                    for t in &data.tracks {
                        if let Track::Instrument(it) = t
                            && it.instrument == Some(inst.id)
                        {
                            count += it
                                .sends
                                .iter()
                                .filter(|s| !s.pre_fader && (!is_mute || s.enabled))
                                .count();
                        }
                    }
                }
                Ok(count)
            }
            TargetOwner::Bus(bus_id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                if *bus_id == data.master.id {
                    if key.as_str() != "volume" {
                        return Err(unknown_parameter(&abs.parameter));
                    }
                    let base = data.master.volume.as_gain().as_f32();
                    if !(0.0..=2.0).contains(&base) {
                        return Err(ModGridRefusal::MasterVolume.into());
                    }
                } else if !matches!(key.as_str(), "volume" | "pan" | "mute") {
                    return Err(unknown_parameter(&abs.parameter));
                }
                Ok(1)
            }
            TargetOwner::Track(_) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                if !matches!(key.as_str(), "volume" | "pan" | "mute") {
                    return Err(unknown_parameter(&abs.parameter));
                }
                Ok(1)
            }
            TargetOwner::Instance(_) | TargetOwner::Patch(_) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                if !matches!(key.as_str(), "trim" | "volume") {
                    return Err(unknown_parameter(&abs.parameter));
                }
                Ok(1 + send_chains::copies(data, &abs.owner))
            }
            TargetOwner::Node(node_id) => {
                let node =
                    find_authored_node(snapshot, *node_id).ok_or(ModGridRefusal::Destination)?;
                let _ = node_mod_spec(node, &abs.parameter)?;
                Ok(1 + send_chains::copies(data, &abs.owner))
            }
        },
        ModGridTarget::Relative(rel) => match rel {
            RelativeTarget::ThisTrackPerformanceMix(_) => {
                if assigned_track.is_none() {
                    return Err(ModGridRefusal::NoAssignedTrack.into());
                }
                Ok(1)
            }
            _ => Err(ModGridRefusal::TrackPitch.into()),
        },
    }
}

pub(in super::super) fn size(snapshot: &ProjectSnapshot) -> Result<ModGridSize> {
    let mut out = ModGridSize::default();
    if !has_general_mod_grids(snapshot) {
        return Ok(out);
    }
    for grid in &snapshot.document().data().mod_grids {
        let candidate = grid.data();
        for assigned_track in invocations(grid) {
            for node in &candidate.nodes {
                let at = |error: LowerError| error.at(candidate.id, node.id);
                let nodes = match &node.config {
                    ModGridConfig::Macro { .. } => 1,
                    ModGridConfig::Transport { source } => {
                        let _beats = resolve_transport_bar_beats(snapshot, *source).map_err(at)?;
                        1
                    }
                    ModGridConfig::MidiCc { channel, .. } => {
                        require_omni(channel).map_err(at)?;
                        1
                    }
                    ModGridConfig::AudioTap { .. } => {
                        // A mono downmix and an envelope follower, each with one cable in.
                        out.edges = out.edges.saturating_add(2);
                        2
                    }
                    ModGridConfig::Module { definition, seed } => {
                        lower_module_kind(snapshot, definition, *seed, node.id).map_err(at)?;
                        1
                    }
                    ModGridConfig::Target {
                        target,
                        combine: ModCombine::Add,
                        ..
                    } => {
                        target_slot_count(snapshot, target, assigned_track).map_err(at)?;
                        0
                    }
                };
                out.nodes = out.nodes.saturating_add(nodes);
            }
            for edge in &candidate.edges {
                let src = endpoint(candidate, edge.from.node)?;
                let dst = endpoint(candidate, edge.to.node)?;
                let _outlet =
                    outlet(src, &edge.from.port).map_err(|error| error.at(candidate.id, src.id))?;
                let at = |error: LowerError| error.at(candidate.id, dst.id);
                let edges = match &dst.config {
                    ModGridConfig::Target { target, .. } => {
                        target_inlet(&edge.to.port).map_err(at)?;
                        target_slot_count(snapshot, target, assigned_track).map_err(at)?
                    }
                    _ => {
                        let _inlet = inlet(dst, &edge.to.port).map_err(at)?;
                        1
                    }
                };
                out.edges = out.edges.saturating_add(edges);
            }
        }
    }
    Ok(out)
}
