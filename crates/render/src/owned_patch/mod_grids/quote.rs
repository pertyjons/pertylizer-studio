//! Bounds the storage that Mod Grids need.
use super::*;

#[derive(Clone, Copy)]
pub(in super::super) struct ModGridQuote {
    pub(in super::super) nodes: usize,
    pub(in super::super) edges: usize,
    pub(in super::super) modulations: usize,
    pub(in super::super) signals: usize,
    /// LFOs with an identity of their own.
    pub(in super::super) lfos: usize,
    /// What observing the signals adds. It is not part of the authored graph. With
    /// nothing here, no signal is observed.
    pub(in super::super) watched: signals::Storage,
    pub(in super::super) max_grid_nodes: usize,
    pub(in super::super) max_resolved_targets: usize,
    pub(in super::super) scratch_bytes: RuntimeBytes,
}

impl Default for ModGridQuote {
    fn default() -> Self {
        Self {
            nodes: 0,
            edges: 0,
            modulations: 0,
            signals: 0,
            lfos: 0,
            watched: signals::storage(0),
            max_grid_nodes: 0,
            max_resolved_targets: 0,
            scratch_bytes: RuntimeBytes::new(0),
        }
    }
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
            TargetOwner::Track(track_id) => {
                let ParameterSelector::Native(key) = &abs.parameter else {
                    return Err(unknown_parameter(&abs.parameter));
                };
                if !matches!(key.as_str(), "volume" | "pan" | "mute") {
                    return Err(unknown_parameter(&abs.parameter));
                }
                if track_shares_instrument(snapshot, *track_id) {
                    return Err(ModGridRefusal::SharedInstrument { track: *track_id }.into());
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
                Ok(1)
            }
            TargetOwner::Node(node_id) => {
                let node =
                    find_authored_node(snapshot, *node_id).ok_or(ModGridRefusal::Destination)?;
                let _ = node_mod_spec(node, &abs.parameter)?;
                Ok(1)
            }
        },
        ModGridTarget::Relative(rel) => match rel {
            RelativeTarget::ThisTrackPerformanceMix(_) => {
                let track_id = assigned_track.ok_or(ModGridRefusal::NoAssignedTrack)?;
                if track_shares_instrument(snapshot, track_id) {
                    return Err(ModGridRefusal::SharedInstrument { track: track_id }.into());
                }
                Ok(1)
            }
            _ => Err(ModGridRefusal::TrackPitch.into()),
        },
    }
}

pub(in super::super) fn quote(snapshot: &ProjectSnapshot) -> Result<ModGridQuote> {
    if !has_general_mod_grids(snapshot) {
        return Ok(ModGridQuote::default());
    }
    let data = snapshot.document().data();
    let mut out = ModGridQuote::default();
    for grid in &data.mod_grids {
        let candidate = grid.data();
        for (assigned_track, observed) in signals::runs(grid) {
            out.max_grid_nodes = out.max_grid_nodes.max(candidate.nodes.len());
            for node in &candidate.nodes {
                let outlets = if observed {
                    module_outlets(&node.config).len()
                } else {
                    0
                };
                out.signals = out
                    .signals
                    .checked_add(outlets)
                    .ok_or(Fault::Overflow("mod grid signals"))?;
                if observed && is_lfo(&node.config) {
                    out.lfos = out
                        .lfos
                        .checked_add(1)
                        .ok_or(Fault::Overflow("mod grid LFOs"))?;
                }
                match &node.config {
                    ModGridConfig::Macro { .. } => {
                        out.nodes = out
                            .nodes
                            .checked_add(1)
                            .ok_or(Fault::Overflow("mod grid nodes"))?;
                    }
                    ModGridConfig::Transport { source } => {
                        let _ = resolve_transport_bar_beats(snapshot, *source)
                            .map_err(|error| error.at(candidate.id, node.id))?;
                        out.nodes = out
                            .nodes
                            .checked_add(1)
                            .ok_or(Fault::Overflow("mod grid nodes"))?;
                    }
                    ModGridConfig::MidiCc { channel, .. } => {
                        require_omni(channel).map_err(|error| error.at(candidate.id, node.id))?;
                        out.nodes = out
                            .nodes
                            .checked_add(1)
                            .ok_or(Fault::Overflow("mod grid nodes"))?;
                    }
                    ModGridConfig::AudioTap { .. } => {
                        // StereoToMono downmix + EnvelopeFollower = 2 nodes, 2 audio edges.
                        out.nodes = out
                            .nodes
                            .checked_add(2)
                            .ok_or(Fault::Overflow("mod grid nodes"))?;
                        out.edges = out
                            .edges
                            .checked_add(2)
                            .ok_or(Fault::Overflow("mod grid edges"))?;
                    }
                    ModGridConfig::Module { definition, seed } => {
                        let _ = lower_module_kind(snapshot, definition, *seed, node.id)
                            .map_err(|error| error.at(candidate.id, node.id))?;
                        out.nodes = out
                            .nodes
                            .checked_add(1)
                            .ok_or(Fault::Overflow("mod grid nodes"))?;
                    }
                    ModGridConfig::Target {
                        target,
                        combine: ModCombine::Add,
                        ..
                    } => {
                        let _ = target_slot_count(snapshot, target, assigned_track)
                            .map_err(|error| error.at(candidate.id, node.id))?;
                    }
                }
            }
            for edge in &candidate.edges {
                let src = endpoint(candidate, edge.from.node)?;
                let dst = endpoint(candidate, edge.to.node)?;
                let _ =
                    outlet(src, &edge.from.port).map_err(|error| error.at(candidate.id, src.id))?;
                match &dst.config {
                    ModGridConfig::Target { target, .. } => {
                        target_inlet(&edge.to.port)
                            .map_err(|error| error.at(candidate.id, dst.id))?;
                        let slots = target_slot_count(snapshot, target, assigned_track)
                            .map_err(|error| error.at(candidate.id, dst.id))?;
                        out.max_resolved_targets = out.max_resolved_targets.max(slots);
                        out.modulations = out
                            .modulations
                            .checked_add(slots)
                            .ok_or(Fault::Overflow("mod grid modulations"))?;
                    }
                    _ => {
                        let _ = inlet(dst, &edge.to.port)
                            .map_err(|error| error.at(candidate.id, dst.id))?;
                        out.edges = out
                            .edges
                            .checked_add(1)
                            .ok_or(Fault::Overflow("mod grid edges"))?;
                    }
                }
            }
        }
    }
    out.watched = signals::storage(out.signals);
    let local_nodes_bytes = source_storage::bytes::<LocalNode>(
        source_storage::SourceStorageEntries::new(out.max_grid_nodes),
        "mod grid local nodes",
    )?;
    let delayed_bytes = source_storage::bytes::<NodeId>(
        source_storage::SourceStorageEntries::new(out.max_grid_nodes),
        "mod grid delayed sources",
    )?;
    let targets_bytes = source_storage::bytes::<ResolvedTargetEntry>(
        source_storage::SourceStorageEntries::new(out.max_resolved_targets),
        "mod grid resolved targets",
    )?;
    out.scratch_bytes = source_storage::add(
        source_storage::add(local_nodes_bytes, delayed_bytes)?,
        targets_bytes,
    )?;
    Ok(out)
}
