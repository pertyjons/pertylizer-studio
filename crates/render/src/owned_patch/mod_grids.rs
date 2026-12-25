//! Lower general project Mod Grids (Global and Track scope) into the unified project IR.
mod modules;
mod quote;
mod targets;
use super::*;
use modules::{lower_module_kind, module_inlet, module_outlet};
use perty_engine::{
    controller::ControllerKind,
    ir::{
        IrNodeKind, ModulationDepth, ModulationTiming, ModulationUnit, TransportClockSource,
        parameters,
    },
};
use perty_project::{
    authoring::recording::RuntimeBytes,
    automation::{AbsoluteTarget, TargetOwner},
    document::{AudioTap, AudioTapOwner, TapPosition, Track},
    graph::{GraphNode, NodeDefinition},
    identity::{BusId, ChannelId, NodeId, TrackId},
    mod_grid::{
        ModCombine, ModGridAudioTap, ModGridConfig, ModGridDefinition, ModGridScope, ModGridTarget,
        ModTransportSource,
    },
    parameter_reference::ParameterSelector,
    timeline::{MixParameter, RelativeTarget},
};
pub(super) use quote::{ModGridQuote, quote};
use targets::{
    ResolvedTargetEntry, ResolvedTargetList, find_authored_node, node_mod_spec, resolve_audio_tap,
    resolve_mod_target,
};

/// Returns `true` when `snapshot` has Mod Grids that require general runtime lowering
/// (i.e. anything other than empty or the exact closed static `Macro -> Master.volume` fold
/// without concurrent master-volume automation).
pub(super) fn has_general_mod_grids(snapshot: &ProjectSnapshot) -> bool {
    let data = snapshot.document().data();
    if data.mod_grids.is_empty() {
        return false;
    }
    !is_static_master_shape(snapshot) || automation::automates_master_volume(snapshot)
}

/// Returns `true` when general Mod Grid lowering targets `Master.volume` at runtime and
/// therefore requires the linear-additive clamped `MasterGain` stage matching the static fold.
pub(super) fn targets_master_volume_runtime(snapshot: &ProjectSnapshot) -> bool {
    if !has_general_mod_grids(snapshot) {
        return false;
    }
    let data = snapshot.document().data();
    data.mod_grids.iter().any(|grid| {
        grid.data().nodes.iter().any(|node| {
            matches!(
                &node.config,
                ModGridConfig::Target {
                    target: ModGridTarget::Absolute(AbsoluteTarget {
                        owner: TargetOwner::Bus(bus),
                        parameter: ParameterSelector::Native(key),
                    }),
                    ..
                } if *bus == data.master.id && key.as_str() == "volume"
            )
        })
    })
}

fn track_shares_instrument(snapshot: &ProjectSnapshot, track_id: TrackId) -> bool {
    let data = snapshot.document().data();
    let Some(inst_id) = data.tracks.iter().find_map(|t| match t {
        Track::Instrument(it) if it.id == track_id => it.instrument,
        _ => None,
    }) else {
        return false;
    };
    data.tracks
        .iter()
        .filter(|t| matches!(t, Track::Instrument(it) if it.instrument == Some(inst_id)))
        .count()
        > 1
}

/// Exact structural check for the closed single-grid `Macro -> Master.volume` constant fold.
pub(super) fn is_static_master_shape(snapshot: &ProjectSnapshot) -> bool {
    let data = snapshot.document().data();
    if data.mod_grids.len() != 1 {
        return false;
    }
    let grid = data.mod_grids[0].data();
    if grid.scope != ModGridScope::Global
        || !grid.assigned_tracks.is_empty()
        || grid.nodes.len() != 2
        || grid.edges.len() != 1
    {
        return false;
    }
    let mut macro_id = None;
    let mut target_id = None;
    for node in &grid.nodes {
        match &node.config {
            ModGridConfig::Macro { .. } if macro_id.is_none() => macro_id = Some(node.id),
            ModGridConfig::Target {
                target:
                    ModGridTarget::Absolute(AbsoluteTarget {
                        owner: TargetOwner::Bus(bus),
                        parameter: ParameterSelector::Native(key),
                    }),
                combine: ModCombine::Add,
                ..
            } if *bus == data.master.id && key.as_str() == "volume" && target_id.is_none() => {
                target_id = Some(node.id);
            }
            _ => return false,
        }
    }
    let (Some(m), Some(t)) = (macro_id, target_id) else {
        return false;
    };
    let edge = &grid.edges[0];
    edge.from.node == m
        && edge.from.port.as_str() == "out"
        && edge.to.node == t
        && edge.to.port.as_str() == "in"
}

fn refuse(snapshot: &ProjectSnapshot) -> Fault {
    Fault::Project {
        namespace: snapshot.document().data().allocation.namespace(),
        field: "Mod Grid execution",
    }
}

enum GridInvocations<'a> {
    Global(std::iter::Once<Option<TrackId>>),
    Track(std::slice::Iter<'a, TrackId>),
}

impl Iterator for GridInvocations<'_> {
    type Item = Option<TrackId>;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Global(iter) => iter.next(),
            Self::Track(iter) => iter.next().copied().map(Some),
        }
    }
}

fn invocations(grid: &ModGridDefinition) -> GridInvocations<'_> {
    let c = grid.data();
    match c.scope {
        ModGridScope::Global => GridInvocations::Global(std::iter::once(None)),
        ModGridScope::Track => GridInvocations::Track(c.assigned_tracks.iter()),
    }
}

fn resolve_transport_bar_beats(
    snapshot: &ProjectSnapshot,
    source: ModTransportSource,
) -> Result<perty_engine::ir::BarBeats> {
    if !matches!(source, ModTransportSource::BarPhase) {
        return Ok(perty_engine::ir::BarBeats::FOUR_FOUR);
    }
    let transport = &snapshot.document().data().transport;
    if !transport.meter_changes.is_empty() {
        return Err(refuse(snapshot));
    }
    let num = f64::from(transport.default_meter.numerator.as_u16());
    let den = f64::from(transport.default_meter.denominator.as_u16());
    checked(perty_engine::ir::BarBeats::new(num * 4.0 / den))
}

pub(super) fn emit(
    mut builder: perty_engine::ir::GraphIrBuilder,
    next: &mut u32,
    snapshot: &ProjectSnapshot,
    authored: &NativeBindings<NodeId, CoreNode>,
    derived: &NativeBindings<DerivedNodeIdentity, CoreNode>,
    modulations: &mut Vec<NativeModulationIdentity>,
    mg_quote: ModGridQuote,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    if !has_general_mod_grids(snapshot) {
        return Ok(builder);
    }
    let data = snapshot.document().data();
    let mut local_nodes: Vec<(NodeId, CoreNode, bool)> = source_storage::reserve(
        source_storage::SourceStorageEntries::new(mg_quote.max_grid_nodes),
        "mod grid local nodes",
    )?;
    let mut from_audio_tap: Vec<NodeId> = source_storage::reserve(
        source_storage::SourceStorageEntries::new(mg_quote.max_grid_nodes),
        "mod grid audio tap reachability",
    )?;
    let mut targets: ResolvedTargetList = source_storage::reserve(
        source_storage::SourceStorageEntries::new(mg_quote.max_resolved_targets),
        "mod grid resolved targets",
    )?;
    for grid in &data.mod_grids {
        let candidate = grid.data();
        for assigned_track in invocations(grid) {
            local_nodes.clear();
            from_audio_tap.clear();
            for node in &candidate.nodes {
                let (kind, tap_source) = match &node.config {
                    ModGridConfig::Macro { value, .. } => (
                        IrNodeKind::ControlConstant {
                            value: checked(NormalizedValue::new(value.as_normalized().as_f32()))?,
                        },
                        None,
                    ),
                    ModGridConfig::Transport { source } => {
                        let src = match source {
                            ModTransportSource::BeatPhase => TransportClockSource::BeatPhase,
                            ModTransportSource::BarPhase => TransportClockSource::BarPhase,
                            ModTransportSource::Tempo => TransportClockSource::Tempo,
                            ModTransportSource::PositionBeats => {
                                TransportClockSource::PositionBeats
                            }
                        };
                        let tempo = clock_tempo(&data.transport, node.id)?;
                        let bar_beats = resolve_transport_bar_beats(snapshot, *source)?;
                        (
                            IrNodeKind::TransportClock {
                                source: src,
                                tempo,
                                bar_beats,
                            },
                            None,
                        )
                    }
                    ModGridConfig::MidiCc { cc, channel, .. } => {
                        if !matches!(
                            channel.effective(),
                            perty_project::document::MidiChannelSelection::Omni {}
                        ) {
                            return Err(refuse(snapshot));
                        }
                        (
                            IrNodeKind::Controller {
                                kind: ControllerKind::MidiCc(*cc),
                            },
                            None,
                        )
                    }
                    ModGridConfig::AudioTap { source } => {
                        let tapped = resolve_audio_tap(snapshot, source, authored, derived)?;
                        let settings = perty_engine::voice::EnvelopeFollowerSettings {
                            attack: checked(perty_engine::quantities::Milliseconds::new(10.0))?,
                            release: checked(perty_engine::quantities::Milliseconds::new(50.0))?,
                            sensitivity: NormalizedValue::FULL,
                        };
                        (IrNodeKind::EnvelopeFollower { settings }, Some(tapped))
                    }
                    ModGridConfig::Module { definition, seed } => (
                        lower_module_kind(snapshot, definition, *seed, node.id)?,
                        None,
                    ),
                    ModGridConfig::Target { .. } => continue,
                };
                let core_id = CoreNode::new(*next);
                *next = next
                    .checked_add(1)
                    .ok_or(Fault::Overflow("mod grid node address"))?;
                if let Some(tapped) = tap_source {
                    let downmix_id = CoreNode::new(*next);
                    *next = next
                        .checked_add(1)
                        .ok_or(Fault::Overflow("mod grid downmix node address"))?;
                    builder = builder
                        .node(downmix_id, IrNodeKind::StereoToMono, ExecutionScope::Global)
                        .node(core_id, kind, ExecutionScope::Global)
                        .connect(
                            (tapped, PortId::FIRST),
                            (downmix_id, PortId::FIRST),
                            SignalDomain::Audio,
                        )
                        .connect(
                            (downmix_id, PortId::FIRST),
                            (core_id, PortId::FIRST),
                            SignalDomain::Audio,
                        );
                } else {
                    builder = builder.node(core_id, kind, ExecutionScope::Global);
                }
                source_storage::push(
                    &mut local_nodes,
                    (node.id, core_id, tap_source.is_some()),
                    "mod grid local nodes",
                )?;
            }

            // Track which nodes are downstream of an AudioTap so their modulation edges use
            // PreviousQuantum (avoiding same-quantum audio -> control -> audio cycles).
            for &(id, _, is_tap) in &local_nodes {
                if is_tap {
                    source_storage::push(
                        &mut from_audio_tap,
                        id,
                        "mod grid audio tap reachability",
                    )?;
                }
            }
            let mut changed = true;
            while changed {
                changed = false;
                for edge in &candidate.edges {
                    if from_audio_tap.contains(&edge.from.node)
                        && !from_audio_tap.contains(&edge.to.node)
                    {
                        source_storage::push(
                            &mut from_audio_tap,
                            edge.to.node,
                            "mod grid audio tap reachability",
                        )?;
                        changed = true;
                    }
                }
            }

            for edge in &candidate.edges {
                let src = candidate
                    .nodes
                    .iter()
                    .find(|n| n.id == edge.from.node)
                    .ok_or_else(|| refuse(snapshot))?;
                let dst = candidate
                    .nodes
                    .iter()
                    .find(|n| n.id == edge.to.node)
                    .ok_or_else(|| refuse(snapshot))?;
                let (src_port, src_domain) = module_outlet(&src.config, edge.from.port.as_str())
                    .ok_or_else(|| refuse(snapshot))?;
                let src_core = local_nodes
                    .iter()
                    .find_map(|&(id, core, _)| (id == src.id).then_some(core))
                    .ok_or_else(|| refuse(snapshot))?;
                match &dst.config {
                    ModGridConfig::Target {
                        target,
                        amount,
                        combine: ModCombine::Add,
                    } => {
                        if edge.to.port.as_str() != "in" {
                            return Err(refuse(snapshot));
                        }
                        resolve_mod_target(
                            snapshot,
                            target,
                            assigned_track,
                            authored,
                            derived,
                            &mut targets,
                        )?;
                        let timing = if from_audio_tap.contains(&src.id) {
                            ModulationTiming::PreviousQuantum
                        } else {
                            ModulationTiming::CurrentQuantum
                        };
                        for &(target_core, param, unit, scale, target_identity) in &targets {
                            let scaled = amount.as_f32() * scale;
                            let depth = ModulationDepth::new(unit, scaled)?;
                            builder = builder.modulate_with_timing(
                                (src_core, src_port),
                                (target_core, param),
                                depth,
                                timing,
                            );
                            source_storage::push(
                                modulations,
                                NativeModulationIdentity::mod_grid(
                                    candidate.id,
                                    edge.id,
                                    assigned_track,
                                    target_identity,
                                    param,
                                ),
                                "project modulation identities",
                            )?;
                        }
                    }
                    _ => {
                        let (dst_port, dst_domain) =
                            module_inlet(&dst.config, edge.to.port.as_str())
                                .ok_or_else(|| refuse(snapshot))?;
                        if src_domain != dst_domain {
                            return Err(refuse(snapshot));
                        }
                        let dst_core = local_nodes
                            .iter()
                            .find_map(|&(id, core, _)| (id == dst.id).then_some(core))
                            .ok_or_else(|| refuse(snapshot))?;
                        builder =
                            builder.connect((src_core, src_port), (dst_core, dst_port), dst_domain);
                    }
                }
            }
        }
    }
    Ok(builder)
}
