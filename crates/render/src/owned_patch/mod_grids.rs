//! Lower general project Mod Grids (Global and Track scope) into the unified project IR.
mod alone;
mod modules;
mod reach;
mod refusal;
mod scripts;
mod signals;
mod size;
mod targets;
use super::*;
pub(super) use alone::Alone;
use modules::{lower_module_kind, module_inlet, module_outlet, module_outlets};
use perty_engine::{
    controller::ControllerKind,
    ir::{
        IrNodeKind, ModulationDepth, ModulationTiming, ModulationUnit, TransportClockSource,
        parameters,
    },
};
use perty_project::{
    automation::{AbsoluteTarget, TargetOwner},
    document::{AudioTap, AudioTapOwner, TapPosition, Track},
    graph::{GraphNode, NodeDefinition},
    identity::{BusId, ChannelId, NodeId, TrackId},
    mod_grid::{
        ModGridAudioTap, ModGridCandidate, ModGridConfig, ModGridDefinition, ModGridNode,
        ModGridScope, ModGridTarget, ModTransportSource,
    },
    parameter_reference::ParameterSelector,
    timeline::{MixParameter, RelativeTarget},
    values::PortKey,
};
pub use reach::{MixChannel, ModGridReach, mod_grid_channels};
pub use refusal::ModGridRefusal;
use refusal::{LowerError, Lowered};
pub(super) use signals::{ModGridSignal, identity as signal_identity, signals};
pub(super) use size::size;
use targets::{
    ResolvedTargetList, node_mod_spec, resolve_audio_tap, resolve_mod_target, unknown_parameter,
};

/// The stage for the master volume. One that a Mod Grid changes has to add to it.
pub(super) fn master_fader(snapshot: &ProjectSnapshot, level: Amplitude) -> IrNodeKind {
    let data = snapshot.document().data();
    let moved = data.mod_grids.iter().any(|grid| {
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
    });
    if moved {
        IrNodeKind::MasterGain { level }
    } else {
        IrNodeKind::Trim { level }
    }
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

fn target_inlet(port: &PortKey) -> Lowered<()> {
    if port.as_str() == "in" {
        return Ok(());
    }
    Err(ModGridRefusal::Input(port.clone()).into())
}

fn require_omni(channel: &perty_project::document::MidiChannelSelection) -> Lowered<()> {
    if matches!(
        channel,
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

/// Whether a signal from one module arrives at the other (including `from == to`).
fn leads_to(cables: &[(NodeId, NodeId)], from: NodeId, to: NodeId) -> bool {
    let mut reached = vec![from];
    let mut at = 0;
    while let Some(&node) = reached.get(at) {
        if node == to {
            return true;
        }
        for (_, next) in cables.iter().filter(|(source, _)| *source == node) {
            if !reached.contains(next) {
                reached.push(*next);
            }
        }
        at += 1;
    }
    false
}

/// Whether `from` has a non-empty directed path to `to` in `adj` (O(V + E)).
fn has_directed_path(adj: &BTreeMap<NodeId, Vec<NodeId>>, from: NodeId, to: NodeId) -> bool {
    let Some(starts) = adj.get(&from) else {
        return false;
    };
    let mut stack: Vec<NodeId> = starts.clone();
    let mut visited = BTreeSet::new();
    while let Some(node) = stack.pop() {
        if node == to {
            return true;
        }
        if visited.insert(node)
            && let Some(next) = adj.get(&node)
        {
            stack.extend_from_slice(next);
        }
    }
    false
}

/// How the engine runs a module, and the signal that an audio tap follows. A target is
/// no module of its own.
fn module(
    snapshot: &ProjectSnapshot,
    node: &ModGridNode,
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
) -> Lowered<Option<(IrNodeKind, Option<CoreNode>)>> {
    let data = snapshot.document().data();
    Ok(Some(match &node.config {
        ModGridConfig::Macro { value, .. } => (
            IrNodeKind::ControlConstant {
                value: value.as_normalized(),
            },
            None,
        ),
        ModGridConfig::Transport { source } => {
            let src = match source {
                ModTransportSource::BeatPhase => TransportClockSource::BeatPhase,
                ModTransportSource::BarPhase => TransportClockSource::BarPhase,
                ModTransportSource::Tempo => TransportClockSource::Tempo,
                ModTransportSource::PositionBeats => TransportClockSource::PositionBeats,
            };
            (transport_clock(&data.transport, src)?, None)
        }
        ModGridConfig::MidiCc { cc, channel, .. } => {
            require_omni(channel)?;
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
        ModGridConfig::Module { definition } => {
            (lower_module_kind(snapshot, definition, node.id)?, None)
        }
        ModGridConfig::Target { .. } => return Ok(None),
    }))
}

/// The plan that the grids are made for.
pub(super) enum Plan<'a> {
    /// The song, where the outputs of the grids can be watched.
    Song { watched: bool },
    /// One instrument, for a key or a loop.
    Alone(&'a Alone<'a>),
}

pub(super) fn emit(
    mut builder: perty_engine::ir::GraphIrBuilder,
    next: &mut u32,
    (snapshot, rate): (&ProjectSnapshot, perty_engine::quantities::SampleRate),
    authored: &BTreeMap<NodeId, CoreNode>,
    derived: &mut BTreeMap<DerivedNodeIdentity, CoreNode>,
    (modulations, dispositions): (&mut Vec<NativeModulationIdentity>, &mut Vec<Disposition>),
    plan: Plan<'_>,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    let data = snapshot.document().data();
    let is_song = matches!(plan, Plan::Song { .. });
    let mut local_nodes: Vec<LocalNode> = Vec::new();
    let mut delayed: Vec<NodeId> = Vec::new();
    let mut targets: ResolvedTargetList = Vec::new();
    let mut global_shared = scripts::GlobalShared::new();
    // A module or a cable that cannot run is left out, and so is what it feeds.
    let mut skip = |fault: &Fault| {
        let item = Disposition::left_out(snapshot, "a part of a Mod Grid", fault);
        note(dispositions, item);
    };
    for grid in &data.mod_grids {
        let candidate = grid.data();
        for (assigned_track, first) in signals::runs(grid) {
            let observed = first && matches!(plan, Plan::Song { watched: true });
            let kept = match plan {
                Plan::Song { .. } => None,
                Plan::Alone(alone) => Some(alone.heard(candidate, assigned_track)),
            };
            let plays = |id| kept.as_ref().is_none_or(|kept| kept.contains(&id));
            local_nodes.clear();
            delayed.clear();
            let mut prepared_scripts: Vec<scripts::PreparedModScript<'_>> = Vec::new();
            for node in candidate.nodes.iter().filter(|node| plays(node.id)) {
                if let ModGridConfig::Module { definition } = &node.config
                    && let NodeDefinition::Script(script_def) = definition.as_ref()
                {
                    match scripts::prepare_hosted_script(node, script_def, rate) {
                        Ok(staged) => prepared_scripts.push(staged),
                        Err(error) => skip(&error.at(candidate.id, node.id)),
                    }
                    continue;
                }
                let (kind, tap_source) = match module(snapshot, node, authored, derived) {
                    Ok(Some(module)) => module,
                    Ok(None) => continue,
                    Err(error) => {
                        skip(&error.at(candidate.id, node.id));
                        continue;
                    }
                };
                let core_id = take_address(next, "mod grid node address")?;
                // A track that is listed again gives an equal run, which needs no identity.
                builder = if first {
                    let id = signals::module_identity(snapshot, node.id, assigned_track)?;
                    builder.derived_node(core_id, id, kind, ExecutionScope::Global)
                } else {
                    builder.node(core_id, kind, ExecutionScope::Global)
                };
                let mut heard = None;
                if let Some(tapped) = tap_source {
                    let downmix_id = take_address(next, "mod grid downmix node address")?;
                    heard = Some(downmix_id);
                    builder = builder
                        .node(
                            downmix_id,
                            IrNodeKind::StereoToMono { side: None },
                            ExecutionScope::Global,
                        )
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
                }
                for (_, port) in module_outlets(&node.config).iter().filter(|_| observed) {
                    let signal = signals::identity(snapshot, node.id, *port, assigned_track)?;
                    builder = signals::watch(builder, next, (core_id, *port), signal, derived)?;
                }
                local_nodes.push(LocalNode {
                    id: node.id,
                    core: core_id,
                    heard,
                    runs_ahead: perty_engine::node::runs_ahead(kind),
                });
            }

            // Build the effective dependency graph once: non-script cables plus ONLY script
            // cables targeting an input (`in1..in4`) that the script actually reads.
            let mut effective_adj: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
            let mut effective_edges: Vec<(NodeId, NodeId)> = Vec::new();
            for edge in candidate
                .edges
                .iter()
                .filter(|e| plays(e.from.node) && plays(e.to.node))
            {
                let dst_script = prepared_scripts.iter().find(|s| s.node.id == edge.to.node);
                let active = match dst_script {
                    Some(staged) => staged.consumes_port(edge.to.port.as_str()),
                    None => true,
                };
                if active {
                    effective_adj
                        .entry(edge.from.node)
                        .or_default()
                        .push(edge.to.node);
                    effective_edges.push((edge.from.node, edge.to.node));
                }
            }

            // Bind prepared Control YAMS scripts in effective topological order. When a cycle
            // blocks progress, only actual cycle members are refused with `Circle`; downstream
            // non-cyclic scripts are then cleanly omitted via missing-upstream propagation while
            // independent scripts still compile.
            let mut cables = Vec::new();
            let mut bad_cable_reports = Vec::new();
            while !prepared_scripts.is_empty() {
                let pending_ids: Vec<NodeId> = prepared_scripts.iter().map(|s| s.node.id).collect();
                let ready_pos = prepared_scripts.iter().position(|staged| {
                    !pending_ids
                        .iter()
                        .any(|&pending| has_directed_path(&effective_adj, pending, staged.node.id))
                });
                let Some(pos) = ready_pos else {
                    let cyclic_ids: BTreeSet<NodeId> = pending_ids
                        .iter()
                        .copied()
                        .filter(|&id| has_directed_path(&effective_adj, id, id))
                        .collect();
                    if cyclic_ids.is_empty() {
                        for staged in prepared_scripts.drain(..) {
                            skip(
                                &LowerError::from(ModGridRefusal::Circle)
                                    .at(candidate.id, staged.node.id),
                            );
                        }
                        break;
                    }
                    let mut i = 0;
                    while i < prepared_scripts.len() {
                        if cyclic_ids.contains(&prepared_scripts[i].node.id) {
                            let staged = prepared_scripts.remove(i);
                            skip(
                                &LowerError::from(ModGridRefusal::Circle)
                                    .at(candidate.id, staged.node.id),
                            );
                        } else {
                            i += 1;
                        }
                    }
                    continue;
                };
                let staged = prepared_scripts.remove(pos);
                let node = staged.node;
                let core_id = take_address(next, "mod grid script node address")?;
                let ctx = scripts::ScriptEmitContext {
                    snapshot,
                    candidate,
                    assigned_track,
                    is_song,
                    local_nodes: &local_nodes,
                };
                bad_cable_reports.clear();
                let compiled = match scripts::bind_hosted_script(
                    &ctx,
                    staged,
                    core_id,
                    next,
                    &global_shared,
                    &mut bad_cable_reports,
                ) {
                    Ok(Some(ok)) => ok,
                    Ok(None) => {
                        for (bad_node, err) in bad_cable_reports.drain(..) {
                            skip(&err.at(candidate.id, bad_node));
                        }
                        continue;
                    }
                    Err(error) => {
                        skip(&error.at(candidate.id, node.id));
                        continue;
                    }
                };
                for (bad_node, err) in bad_cable_reports.drain(..) {
                    skip(&err.at(candidate.id, bad_node));
                }
                for (source, shared_id, kind) in compiled.new_shared {
                    builder = builder.node(shared_id, kind, ExecutionScope::Global);
                    global_shared.insert(source, shared_id);
                }
                for src_id in compiled.incoming {
                    cables.push((src_id, node.id));
                }
                builder = builder.script(compiled.program, ExecutionScope::Global);
                for (_, port) in module_outlets(&node.config).iter().filter(|_| observed) {
                    let signal = signals::identity(snapshot, node.id, *port, assigned_track)?;
                    builder = signals::watch(builder, next, (core_id, *port), signal, derived)?;
                }
                local_nodes.push(LocalNode {
                    id: node.id,
                    core: core_id,
                    heard: None,
                    runs_ahead: compiled.runs_ahead,
                });
            }

            // A source that runs in the main walk, and everything after it along effective cables,
            // is read one quantum later. Patches follow the same rule for their own modulators.
            for node in &local_nodes {
                if !node.runs_ahead {
                    delayed.push(node.id);
                }
            }
            let mut changed = true;
            while changed {
                changed = false;
                for &(from, to) in &effective_edges {
                    if delayed.contains(&from) && !delayed.contains(&to) {
                        delayed.push(to);
                        changed = true;
                    }
                }
            }

            for edge in (candidate.edges.iter()).filter(|edge| plays(edge.to.node)) {
                let src = endpoint(candidate, edge.from.node)?;
                let dst = endpoint(candidate, edge.to.node)?;
                let Some(source) = local_nodes.iter().find(|node| node.id == src.id) else {
                    continue;
                };
                let (src_port, src_domain) = match outlet(src, &edge.from.port) {
                    Ok(outlet) => outlet,
                    Err(error) => {
                        skip(&error.at(candidate.id, src.id));
                        continue;
                    }
                };
                let src_core = source.core;
                match &dst.config {
                    ModGridConfig::Target { target, amount } => {
                        let resolved = target_inlet(&edge.to.port)
                            .and_then(|()| {
                                size::target_slot_count(snapshot, target, assigned_track)
                            })
                            .and_then(|_| {
                                resolve_mod_target(
                                    snapshot,
                                    target,
                                    assigned_track,
                                    authored,
                                    derived,
                                    &mut targets,
                                )
                            });
                        if let Err(error) = resolved {
                            skip(&error.at(candidate.id, dst.id));
                            continue;
                        }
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
                            modulations.push(NativeModulationIdentity::mod_grid(
                                candidate.id,
                                edge.id,
                                assigned_track,
                                target_identity,
                                param,
                            ));
                        }
                    }
                    _ => {
                        let Some(dst_core) = local_nodes
                            .iter()
                            .find_map(|node| (node.id == dst.id).then_some(node.core))
                        else {
                            continue;
                        };
                        let (dst_port, dst_domain) = match inlet(dst, &edge.to.port) {
                            Ok(inlet) => inlet,
                            Err(error) => {
                                skip(&error.at(candidate.id, dst.id));
                                continue;
                            }
                        };
                        // Hosted Control YAMS scripts already connect their `in1..in4` signal
                        // bindings inside `builder.script(...)`; skip duplicate raw cables.
                        if matches!(
                            &dst.config,
                            ModGridConfig::Module { definition }
                                if matches!(definition.as_ref(), NodeDefinition::Script(_))
                        ) {
                            continue;
                        }
                        // An audio input hears the tapped signal itself, not its level.
                        let (src_core, src_port, src_domain) = match source.heard {
                            Some(heard) if dst_domain == SignalDomain::Audio => {
                                (heard, PortId::FIRST, SignalDomain::Audio)
                            }
                            _ => (src_core, src_port, src_domain),
                        };
                        if src_domain != dst_domain {
                            let refusal = ModGridRefusal::AudioInput(edge.to.port.clone());
                            skip(&LowerError::from(refusal).at(candidate.id, dst.id));
                            continue;
                        }
                        if leads_to(&cables, dst.id, src.id) {
                            skip(
                                &LowerError::from(ModGridRefusal::Circle).at(candidate.id, dst.id),
                            );
                            continue;
                        }
                        cables.push((src.id, dst.id));
                        builder =
                            builder.connect((src_core, src_port), (dst_core, dst_port), dst_domain);
                    }
                }
            }
        }
    }
    Ok(builder)
}
