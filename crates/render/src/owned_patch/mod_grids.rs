//! Lower general project Mod Grids (Global and Track scope) into the unified project IR.
mod modules;
mod quote;
mod reach;
mod refusal;
mod signals;
mod targets;
use super::*;
use modules::{lower_module_kind, module_inlet, module_outlet, module_outlets};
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
        ModCombine, ModGridAudioTap, ModGridCandidate, ModGridConfig, ModGridDefinition,
        ModGridNode, ModGridScope, ModGridTarget, ModMidiChannelSelection, ModTransportSource,
    },
    parameter_reference::ParameterSelector,
    timeline::{MixParameter, RelativeTarget},
    values::PortKey,
};
pub(super) use quote::{ModGridQuote, quote};
pub use reach::{MixChannel, ModGridReach, mod_grid_channels};
pub use refusal::ModGridRefusal;
use refusal::{LowerError, Lowered};
pub(super) use signals::{ModGridSignal, identity as signal_identity, signals};
use targets::{
    ResolvedTargetEntry, ResolvedTargetList, find_authored_node, node_mod_spec, resolve_audio_tap,
    resolve_mod_target, unknown_parameter,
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

/// A grid module in the graph being built.
struct LocalNode {
    id: NodeId,
    core: CoreNode,
    /// The mono signal that an audio tap follows, for modules that listen themselves.
    heard: Option<CoreNode>,
    runs_ahead: bool,
}

/// The node at one end of a cable. A Mod Grid definition admits no other cables.
fn endpoint(grid: &ModGridCandidate, id: NodeId) -> Result<&ModGridNode> {
    grid.nodes
        .iter()
        .find(|node| node.id == id)
        .ok_or(Fault::ProjectGraph("Mod Grid cable endpoint"))
}

fn outlet(node: &ModGridNode, port: &PortKey) -> Lowered<(PortId, SignalDomain)> {
    module_outlet(&node.config, port.as_str())
        .ok_or_else(|| ModGridRefusal::Output(port.clone()).into())
}

fn inlet(node: &ModGridNode, port: &PortKey) -> Lowered<(PortId, SignalDomain)> {
    module_inlet(&node.config, port.as_str())
        .ok_or_else(|| ModGridRefusal::Input(port.clone()).into())
}

/// Whether a source can be evaluated before the quantum's timed controls are placed.
fn runs_ahead(config: &ModGridConfig) -> bool {
    match config {
        ModGridConfig::Module { .. } => is_lfo(config),
        ModGridConfig::AudioTap { .. } => false,
        _ => true,
    }
}

fn is_lfo(config: &ModGridConfig) -> bool {
    matches!(config, ModGridConfig::Module { definition, .. }
        if matches!(definition.as_ref(), NodeDefinition::Lfo(_)))
}

fn target_inlet(port: &PortKey) -> Lowered<()> {
    if port.as_str() == "in" {
        return Ok(());
    }
    Err(ModGridRefusal::Input(port.clone()).into())
}

fn require_omni(channel: &ModMidiChannelSelection) -> Lowered<()> {
    if matches!(
        channel.effective(),
        perty_project::document::MidiChannelSelection::Omni {}
    ) {
        return Ok(());
    }
    Err(ModGridRefusal::MidiChannel.into())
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
) -> Lowered<perty_engine::ir::BarBeats> {
    if !matches!(source, ModTransportSource::BarPhase) {
        return Ok(perty_engine::ir::BarBeats::FOUR_FOUR);
    }
    let transport = &snapshot.document().data().transport;
    if !transport.meter_changes.is_empty() {
        return Err(ModGridRefusal::MeterChange.into());
    }
    let num = f64::from(transport.default_meter.numerator.as_u16());
    let den = f64::from(transport.default_meter.denominator.as_u16());
    Ok(checked(perty_engine::ir::BarBeats::new(num * 4.0 / den))?)
}

pub(super) fn emit(
    mut builder: perty_engine::ir::GraphIrBuilder,
    next: &mut u32,
    snapshot: &ProjectSnapshot,
    authored: &NativeBindings<NodeId, CoreNode>,
    derived: &mut NativeBindings<DerivedNodeIdentity, CoreNode>,
    modulations: &mut Vec<NativeModulationIdentity>,
    mg_quote: ModGridQuote,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    if !has_general_mod_grids(snapshot) {
        return Ok(builder);
    }
    let data = snapshot.document().data();
    let mut local_nodes: Vec<LocalNode> = source_storage::reserve(
        source_storage::SourceStorageEntries::new(mg_quote.max_grid_nodes),
        "mod grid local nodes",
    )?;
    let mut delayed: Vec<NodeId> = source_storage::reserve(
        source_storage::SourceStorageEntries::new(mg_quote.max_grid_nodes),
        "mod grid delayed sources",
    )?;
    let mut targets: ResolvedTargetList = source_storage::reserve(
        source_storage::SourceStorageEntries::new(mg_quote.max_resolved_targets),
        "mod grid resolved targets",
    )?;
    for grid in &data.mod_grids {
        let candidate = grid.data();
        for (assigned_track, first) in signals::runs(grid) {
            let observed = mg_quote.watched.nodes > 0 && first;
            local_nodes.clear();
            delayed.clear();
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
                        let bar_beats = resolve_transport_bar_beats(snapshot, *source)
                            .map_err(|error| error.at(candidate.id, node.id))?;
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
                        require_omni(channel).map_err(|error| error.at(candidate.id, node.id))?;
                        (
                            IrNodeKind::Controller {
                                kind: ControllerKind::MidiCc(*cc),
                            },
                            None,
                        )
                    }
                    ModGridConfig::AudioTap { source } => {
                        let tapped = resolve_audio_tap(snapshot, source, authored, derived)
                            .map_err(|error| error.at(candidate.id, node.id))?;
                        let settings = perty_engine::voice::EnvelopeFollowerSettings {
                            attack: checked(perty_engine::quantities::Milliseconds::new(10.0))?,
                            release: checked(perty_engine::quantities::Milliseconds::new(50.0))?,
                            sensitivity: NormalizedValue::FULL,
                        };
                        (IrNodeKind::EnvelopeFollower { settings }, Some(tapped))
                    }
                    ModGridConfig::Module { definition, seed } => (
                        lower_module_kind(snapshot, definition, *seed, node.id)
                            .map_err(|error| error.at(candidate.id, node.id))?,
                        None,
                    ),
                    ModGridConfig::Target { .. } => continue,
                };
                let core_id = CoreNode::new(*next);
                *next = next
                    .checked_add(1)
                    .ok_or(Fault::Overflow("mod grid node address"))?;
                let mut heard = None;
                if let Some(tapped) = tap_source {
                    let downmix_id = CoreNode::new(*next);
                    *next = next
                        .checked_add(1)
                        .ok_or(Fault::Overflow("mod grid downmix node address"))?;
                    heard = Some(downmix_id);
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
                if first && is_lfo(&node.config) {
                    let lfo = signals::lfo_identity(snapshot, node.id, assigned_track)?;
                    if derived.insert(lfo, core_id)?.is_some() {
                        return Err(Fault::ProjectGraph("duplicate Mod Grid LFO identity"));
                    }
                }
                for (_, port) in module_outlets(&node.config).iter().filter(|_| observed) {
                    let signal = signals::identity(snapshot, node.id, *port, assigned_track)?;
                    builder = signals::watch(builder, next, (core_id, *port), signal, derived)?;
                }
                source_storage::push(
                    &mut local_nodes,
                    LocalNode {
                        id: node.id,
                        core: core_id,
                        heard,
                        runs_ahead: runs_ahead(&node.config),
                    },
                    "mod grid local nodes",
                )?;
            }

            // A source that runs in the main walk, and everything after it, is read one
            // quantum later. Patches follow the same rule for their own modulators.
            for node in &local_nodes {
                if !node.runs_ahead {
                    source_storage::push(&mut delayed, node.id, "mod grid delayed sources")?;
                }
            }
            let mut changed = true;
            while changed {
                changed = false;
                for edge in &candidate.edges {
                    if delayed.contains(&edge.from.node) && !delayed.contains(&edge.to.node) {
                        source_storage::push(
                            &mut delayed,
                            edge.to.node,
                            "mod grid delayed sources",
                        )?;
                        changed = true;
                    }
                }
            }

            for edge in &candidate.edges {
                let src = endpoint(candidate, edge.from.node)?;
                let dst = endpoint(candidate, edge.to.node)?;
                let (src_port, src_domain) =
                    outlet(src, &edge.from.port).map_err(|error| error.at(candidate.id, src.id))?;
                let source = local_nodes
                    .iter()
                    .find(|node| node.id == src.id)
                    .ok_or(Fault::ProjectGraph("Mod Grid cable source"))?;
                let src_core = source.core;
                match &dst.config {
                    ModGridConfig::Target {
                        target,
                        amount,
                        combine: ModCombine::Add,
                    } => {
                        target_inlet(&edge.to.port)
                            .map_err(|error| error.at(candidate.id, dst.id))?;
                        resolve_mod_target(
                            snapshot,
                            target,
                            assigned_track,
                            authored,
                            derived,
                            &mut targets,
                        )
                        .map_err(|error| error.at(candidate.id, dst.id))?;
                        let timing = if delayed.contains(&src.id) {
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
                        let (dst_port, dst_domain) = inlet(dst, &edge.to.port)
                            .map_err(|error| error.at(candidate.id, dst.id))?;
                        // An audio input hears the tapped signal itself, not its level.
                        let (src_core, src_port, src_domain) = match source.heard {
                            Some(heard) if dst_domain == SignalDomain::Audio => {
                                (heard, PortId::FIRST, SignalDomain::Audio)
                            }
                            _ => (src_core, src_port, src_domain),
                        };
                        if src_domain != dst_domain {
                            let refusal = ModGridRefusal::AudioInput(edge.to.port.clone());
                            return Err(LowerError::from(refusal).at(candidate.id, dst.id));
                        }
                        let dst_core = local_nodes
                            .iter()
                            .find_map(|node| (node.id == dst.id).then_some(node.core))
                            .ok_or(Fault::ProjectGraph("Mod Grid cable target"))?;
                        builder =
                            builder.connect((src_core, src_port), (dst_core, dst_port), dst_domain);
                    }
                }
            }
        }
    }
    Ok(builder)
}
