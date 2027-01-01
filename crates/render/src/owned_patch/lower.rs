//! Lowers one instrument graph.
use super::*;
use perty_engine::ir::GraphIrBuilder;
use perty_project::{
    graph::{GraphEdge, GraphEndpoint, GraphNode},
    voice_signals::{ControlMixers, resolve_control_mixers},
};

struct VoiceKinds(BTreeMap<NodeId, Option<IrNodeKind>>);

impl ControlMixers for VoiceKinds {
    type Error = Fault;

    fn contains_control_mixer(&self, id: NodeId) -> bool {
        matches!(self.0.get(&id), Some(Some(IrNodeKind::ControlMixer { .. })))
    }

    fn promote(&mut self, id: NodeId) -> Result<()> {
        let Some(Some(IrNodeKind::Mixer { settings })) = self.0.get(&id).copied() else {
            return Err(unsupported(id, "mixer binding"));
        };
        self.0
            .insert(id, Some(IrNodeKind::ControlMixer { settings }));
        Ok(())
    }
}

/// What a voice gives: every Stereo Output, or the other module that the graph names.
pub(super) fn outputs(graph: &GraphDefinition) -> Result<Vec<(NodeId, PortId)>> {
    let stereo = |node: &GraphNode| matches!(node.definition, NodeDefinition::StereoOutput(_));
    if let Some(named) = &graph.output {
        let node = graph.nodes.iter().find(|node| node.id == named.node);
        if !node.is_some_and(stereo) {
            return node
                .and_then(|node| authored_outlet(&node.definition, named.port.as_str()))
                .map(|port| vec![(named.node, port)])
                .ok_or_else(|| unsupported(graph.id, "output port"));
        }
    }
    let found = graph.nodes.iter().filter(|node| stereo(node));
    let found: Vec<_> = found.map(|node| (node.id, PortId::FIRST)).collect();
    if found.is_empty() {
        return Err(unsupported(graph.id, "missing graph output"));
    }
    Ok(found)
}

pub(super) fn active_nodes(
    graph: &GraphDefinition,
    limits: &NativeLimits,
) -> Result<BTreeSet<NodeId>> {
    let limit = limits.graph_nodes;
    let count = NodeCount::measured(
        u32::try_from(graph.nodes.len()).map_err(|_| Fault::Overflow("source graph nodes"))?,
    );
    if count > limit {
        return Err(Fault::Graph {
            required: count,
            limit,
        });
    }
    let edges = EdgeCount::measured(
        u32::try_from(graph.edges.len()).map_err(|_| Fault::Overflow("source graph edges"))?,
    );
    if edges > limits.graph_edges {
        return Err(Fault::GraphEdges {
            required: edges,
            limit: limits.graph_edges,
        });
    }
    // Note routing is an undirected voice-island property, including side branches.
    let mut active: BTreeSet<_> = (outputs(graph)?.into_iter())
        .map(|(node, _)| node)
        .collect();
    loop {
        let before = active.len();
        for edge in &graph.edges {
            if active.contains(&edge.from.node) || active.contains(&edge.to.node) {
                active.insert(edge.from.node);
                active.insert(edge.to.node);
            }
        }
        if active.len() == before {
            break;
        }
    }
    Ok(active)
}

pub(super) fn selector_preflight(
    snapshot: &ProjectSnapshot,
    graph: &GraphDefinition,
    active: &BTreeSet<NodeId>,
    host: HostProfile,
) -> Result<()> {
    let mut zones = 0_u32;
    let mut work = 0_u64;
    let mut prepared = 0_u64;
    let mut scratch = 0_u64;
    for node in graph.nodes.iter().filter(|node| active.contains(&node.id)) {
        if let NodeDefinition::Sampler(sampler) = &node.definition {
            let map = snapshot
                .document()
                .data()
                .sampling
                .maps()
                .iter()
                .find(|map| map.id() == sampler.map)
                .ok_or_else(|| unsupported(node.id, "sample map"))?;
            if map.zones().is_empty() {
                return Err(unsupported(node.id, "empty runtime map"));
            }
            let count = SamplerZoneCount::measured(
                u32::try_from(map.zones().len())
                    .map_err(|_| Fault::Overflow("selector zone count"))?,
            );
            let required = checked(SelectionRequirements::for_zone_count(count))?;
            zones = zones
                .checked_add(count.get())
                .ok_or(Fault::Overflow("selector zones"))?;
            work = work
                .checked_add(required.work().get())
                .ok_or(Fault::Overflow("selector work"))?;
            prepared = prepared
                .checked_add(checked(required.prepared_map_bytes())?.get())
                .ok_or(Fault::Overflow("selector prepared layout"))?;
            scratch = scratch.max(required.scratch().get());
        }
    }
    let cap = host.limits().sampler_selection();
    let rows = [
        (
            ResourceField::SamplerSelectionZones,
            ResourceAmount::SamplerZones(SamplerZoneCount::measured(zones)),
            ResourceAmount::SamplerZones(cap.map_or(SamplerZoneCount::NONE, |cap| cap.zones())),
            zones > cap.map_or(0, |cap| cap.zones().get()),
        ),
        (
            ResourceField::SamplerSelectionWork,
            ResourceAmount::SamplerWork(SamplerSelectionWork::measured(work)),
            ResourceAmount::SamplerWork(
                cap.map_or(SamplerSelectionWork::measured(0), |cap| cap.work()),
            ),
            work > cap.map_or(0, |cap| cap.work().get()),
        ),
        (
            ResourceField::SamplerSelectionPreparedBytes,
            ResourceAmount::Bytes(PreparedBytes::measured(prepared)),
            ResourceAmount::Bytes(cap.map_or(PreparedBytes::NONE, |cap| cap.prepared())),
            prepared > cap.map_or(0, |cap| cap.prepared().get()),
        ),
        (
            ResourceField::SamplerSelectionScratchBytes,
            ResourceAmount::Bytes(PreparedBytes::measured(scratch)),
            ResourceAmount::Bytes(cap.map_or(PreparedBytes::NONE, |cap| cap.scratch())),
            scratch > cap.map_or(0, |cap| cap.scratch().get()),
        ),
    ];
    for (field, required, available, exceeds) in rows {
        if exceeds {
            return Err(Fault::Preflight {
                field,
                required,
                available,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn simple_kind(node: &perty_project::graph::GraphNode) -> Result<Option<IrNodeKind>> {
    simple_kind_with_transport(node, None)
}

fn simple_kind_with_transport(
    node: &perty_project::graph::GraphNode,
    transport: Option<&perty_project::transport::Transport>,
) -> Result<Option<IrNodeKind>> {
    Ok(Some(match &node.definition {
        NodeDefinition::Sampler(_) | NodeDefinition::Script(_) => return Ok(None),
        NodeDefinition::Envelope(env) => {
            let shaping = perty_engine::voice::EnvelopeShaping {
                time_scale: checked(perty_engine::voice::EnvelopeTimeScale::new(
                    env.time_scale.as_f32(),
                ))?,
                attack_curve: env.attack_curve.as_bipolar(),
                decay_curve: env.decay_curve.as_bipolar(),
                release_curve: env.release_curve.as_bipolar(),
            };
            IrNodeKind::Envelope {
                attack: env.attack.as_seconds(),
                decay: env.decay.as_seconds(),
                sustain: env.sustain.as_normalized(),
                release: env.release.as_seconds(),
                velocity_sensitivity: env.velocity_sensitivity.as_normalized(),
                shaping,
            }
        }
        NodeDefinition::Amplifier(amp) => IrNodeKind::VoiceAmplifier {
            level: amp.level.as_gain(),
            pan: amp.pan.as_bipolar(),
            cv_bipolar: amp.cv_bipolar,
        },
        _ => return native_kinds::kind(node, transport),
    }))
}

fn track_mix(
    ns: ProjectNamespace,
    track: &InstrumentTrack,
) -> Result<(DerivedNodeIdentity, IrNodeKind)> {
    let owner = checked(LogicalTrackIdentity::new(ns, track.id.as_u64()))?;
    Ok((
        checked(DerivedNodeIdentity::new(
            DerivedNodeRole::TrackPerformanceMix { owner },
        ))?,
        IrNodeKind::Balance {
            level: amplitude(track.mix.volume.as_normalized().as_f32())?,
            pan: track.mix.pan.as_bipolar(),
            muted: track.mix.mute,
        },
    ))
}

pub(super) struct GraphProduct<Target = NoteSlot> {
    pub(super) plan: CompiledPlan,
    pub(super) target: Target,
    pub(super) authored: BTreeMap<NodeId, CoreNode>,
    pub(super) derived: BTreeMap<DerivedNodeIdentity, CoreNode>,
    pub(super) lowered_nodes: Vec<IrNode>,
    pub(super) lowered_edges: Vec<perty_engine::ir::IrEdge>,
    pub(super) modulations: Vec<LoweredModulation>,
    pub(super) dispositions: Vec<Disposition>,
}

impl<Target> GraphProduct<Target> {
    pub(super) fn map_target<Next>(self, map: impl FnOnce(Target) -> Next) -> GraphProduct<Next> {
        GraphProduct {
            plan: self.plan,
            target: map(self.target),
            authored: self.authored,
            derived: self.derived,
            lowered_nodes: self.lowered_nodes,
            lowered_edges: self.lowered_edges,
            modulations: self.modulations,
            dispositions: self.dispositions,
        }
    }
}

pub(super) fn lower_graph(
    snapshot: &ProjectSnapshot,
    binding: &Binding<'_>,
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
) -> Result<GraphProduct> {
    compile_route(snapshot, binding.into(), host, limits, policy)
}

/// Canonical IR and metadata before any Core compiler or renderer is constructed.
pub(super) struct GraphIrProduct {
    pub(super) ir: GraphIr,
    pub(super) gate: CoreNode,
    pub(super) gate_source: NodeId,
    pub(super) authored: BTreeMap<NodeId, CoreNode>,
    pub(super) derived: BTreeMap<DerivedNodeIdentity, CoreNode>,
    pub(super) lowered_nodes: Vec<IrNode>,
    pub(super) lowered_edges: Vec<perty_engine::ir::IrEdge>,
    pub(super) modulations: Vec<LoweredModulation>,
    pub(super) dispositions: Vec<Disposition>,
}

/// Lowers one instrument, without the Mod Matrix rows that cannot be played.
pub(super) fn lower_graph_ir<'a>(
    snapshot: &ProjectSnapshot,
    route: impl Into<GraphRoute<'a>>,
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
) -> Result<GraphIrProduct> {
    check_pcm_profile(host, limits)?;
    let route = route.into();
    let mut broken = modulation::BrokenRows::default();
    loop {
        match lower_rows(snapshot, route, host, limits, policy, &mut broken) {
            Err(fault) => broken.take(&route.instance().patch.graph, fault)?,
            lowered => return lowered,
        }
    }
}

fn lower_rows(
    snapshot: &ProjectSnapshot,
    route: GraphRoute<'_>,
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
    broken: &mut modulation::BrokenRows,
) -> Result<GraphIrProduct> {
    let data = snapshot.document().data();
    let instance = route.instance();
    let graph = &instance.patch.graph;
    validate_settings(snapshot, instance, host)?;
    let master_gain = master_gain(snapshot)?;
    let extra_edges = effects::source_budget(snapshot, instance, limits)?;
    let channel_effects = effects::PreparedChain::prepare(
        &instance.channel.inserts,
        &instance.channel.insert_order,
        ExecutionScope::Channel(ChannelTag::new(0)),
        namespace(snapshot),
    )?;
    let master_effects = effects::PreparedChain::prepare(
        &data.master.effects,
        &data.master.effect_order,
        ExecutionScope::Global,
        namespace(snapshot),
    )?;
    let (routes, audible) = modulation::routes(
        graph,
        &active_nodes(graph, limits)?,
        namespace(snapshot),
        limits,
        extra_edges,
        broken,
    )?;
    let active = audible.nodes;
    let mut dispositions = Vec::new();
    for fault in &broken.faults {
        let what = format!("a Mod Matrix row in {}", instance.name);
        note(
            &mut dispositions,
            Disposition::left_out(snapshot, &what, fault),
        );
    }
    let mut nodes = Vec::new();
    for node in &graph.nodes {
        if active.contains(&node.id) {
            nodes.push(node);
        }
    }
    // Canonical ProjectSnapshot validation guarantees globally unique node IDs.
    nodes.sort_unstable_by_key(|node| node.id);
    // Primary Envelope (voice lifetime / note target) selection rule: prefer the lowest-NodeId
    // active Envelope wired to an active Amplifier's `cv` input; fall back to the lowest-NodeId
    // active Envelope when none feeds an Amplifier's `cv` input.
    let primary_envelope = nodes
        .iter()
        .find(|node| {
            matches!(node.definition, NodeDefinition::Envelope(_))
                && graph.edges.iter().any(|edge| {
                    edge.from.node == node.id
                        && edge.to.port.as_str() == "cv"
                        && active.contains(&edge.to.node)
                        && graph.nodes.iter().any(|dst| {
                            dst.id == edge.to.node
                                && matches!(dst.definition, NodeDefinition::Amplifier(_))
                        })
                })
        })
        .or_else(|| {
            nodes
                .iter()
                .find(|node| matches!(node.definition, NodeDefinition::Envelope(_)))
        })
        .map(|node| node.id);
    let mut simple = BTreeMap::new();
    let mut gate = None;
    for node in &nodes {
        let kind = simple_kind_with_transport(node, Some(&data.transport))?
            .map(|mut k| {
                if let IrNodeKind::MultimodeFilter { settings } = &mut k {
                    settings.velocity_sensitivity = instance
                        .performance
                        .velocity_filter_sensitivity
                        .as_normalized();
                }
                if let IrNodeKind::Euclidean { settings } = &mut k {
                    settings.tempo = clock_tempo(&data.transport)?;
                }
                if let IrNodeKind::RandomGates { settings } = &mut k {
                    settings.tempo = clock_tempo(&data.transport)?;
                }
                if let IrNodeKind::TuringMachine { settings } = &mut k {
                    settings.tempo = clock_tempo(&data.transport)?;
                }
                Ok::<_, Fault>(k)
            })
            .transpose()?;
        let kind = match kind {
            Some(IrNodeKind::Envelope {
                attack,
                decay,
                sustain,
                release,
                velocity_sensitivity,
                shaping,
            }) => {
                if primary_envelope == Some(node.id) {
                    gate = Some(node.id);
                    Some(IrNodeKind::Envelope {
                        attack,
                        decay,
                        sustain,
                        release,
                        velocity_sensitivity,
                        shaping,
                    })
                } else {
                    Some(IrNodeKind::AuxEnvelope {
                        attack,
                        decay,
                        sustain,
                        release,
                        velocity_sensitivity,
                        shaping,
                    })
                }
            }
            other => other,
        };
        if simple.insert(node.id, kind).is_some() {
            return Err(unsupported(node.id, "duplicate executable identity"));
        }
    }
    let mut simple = VoiceKinds(simple);
    let active_nodes = &active;
    resolve_control_mixers(
        nodes.iter().copied(),
        |id| {
            graph
                .edges
                .iter()
                .filter(move |edge| edge.to.node == id && active_nodes.contains(&edge.from.node))
                .map(|edge| {
                    nodes
                        .binary_search_by_key(&edge.from.node, |n| n.id)
                        .ok()
                        .and_then(|index| nodes.get(index).copied())
                })
        },
        &mut simple,
    )?;
    // Refuse mixing mono (`in`) and stereo (`in_l`/`in_r`) inputs on the same Amplifier so
    // an authored `in` cable is never silently dropped by stereo-input precedence.
    for node in &nodes {
        if !matches!(node.definition, NodeDefinition::Amplifier(_)) {
            continue;
        }
        if cables::mixed_amplifier_inputs(
            graph
                .edges
                .iter()
                .filter(|edge| edge.to.node == node.id && active.contains(&edge.from.node))
                .map(|edge| edge.to.port.as_str()),
        ) {
            return Err(unsupported(
                node.id,
                "mixed mono and stereo amplifier inputs",
            ));
        }
    }
    let gate = gate
        .or_else(|| {
            nodes.iter().find_map(|node| {
                matches!(node.definition, NodeDefinition::Sampler(_)).then_some(node.id)
            })
        })
        .ok_or_else(|| unsupported(graph.id, "missing authored playable target"))?;
    selector_preflight(snapshot, graph, &active, host)?;
    let tuning_id = match instance.performance.tuning {
        TuningSelection::ProjectDefault {} => data.default_tuning,
        TuningSelection::Definition { tuning } => tuning,
    };
    let tuning = data
        .tunings
        .iter()
        .find(|tuning| tuning.id() == tuning_id)
        .ok_or_else(|| unsupported(instance.id, "tuning binding"))?;
    let prepared_tuning = checked(sampler_core_bridge::prepare_tuning(tuning))?;
    let ns = namespace(snapshot);
    let mut builder = GraphIr::builder();
    let mut authored = BTreeMap::new();
    let mut derived = BTreeMap::new();
    let mut next = 1_u32;
    let mut bank = SamplerResourceBank::new(snapshot, limits.pcm);
    let mut map_index = 0_u32;
    let mut pending_scripts = Vec::new();
    for node in &nodes {
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("execution node address"))?;
        if authored.insert(node.id, id).is_some() {
            return Err(unsupported(node.id, "duplicate executable identity"));
        }
        if let NodeDefinition::Script(script_def) = &node.definition {
            pending_scripts.push((node.id, id, script_def, scripts::ScriptPlace::Module));
            continue;
        }
        let mut kind = match &node.definition {
            NodeDefinition::Sampler(sampler) => {
                let content =
                    bank.prepare(sampler, tuning, host)
                        .map_err(|source| Fault::Sampler {
                            node: node.id,
                            source,
                        })?;
                let mut kind = content.kind;
                if let IrNodeKind::Sampler { map, .. } = &mut kind {
                    *map = perty_engine::sample::SampleMapRef::new(map_index);
                }
                map_index = map_index
                    .checked_add(1)
                    .ok_or(Fault::Overflow("map table"))?;
                builder = builder.sample_map(content.map);
                kind
            }
            _ => simple
                .0
                .get(&node.id)
                .copied()
                .flatten()
                .ok_or_else(|| unsupported(node.id, "prepared kind"))?,
        };
        if node.id == gate
            && let IrNodeKind::Sampler {
                pitch_tracking,
                fine_tune,
                map,
                level,
                velocity_sensitivity,
                start_offset,
                play_mode,
                direction,
            } = kind
        {
            kind = IrNodeKind::NoteSampler {
                pitch_tracking,
                fine_tune,
                map,
                level,
                velocity_sensitivity,
                start_offset,
                play_mode,
                direction,
            };
        }
        let logical = checked(LogicalNodeIdentity::new(ns, node.id.as_u64()))?;
        builder = builder.logical_node(id, logical, kind, ExecutionScope::Voice);
    }
    for sample in bank.samples() {
        builder = builder.sample(sample.clone());
    }
    // Allocate CoreNode addresses for active hosted Mod Matrix Scripts in deterministic route order.
    for route in &routes {
        let modulation::RouteSource::HostedScript { script_node } = route.source else {
            continue;
        };
        if authored.contains_key(&script_node) {
            continue;
        }
        let script_def = graph
            .nodes
            .iter()
            .find_map(|candidate| match &candidate.definition {
                NodeDefinition::ModMatrix(matrix) => matrix.slots().iter().find_map(|slot| {
                    slot.script
                        .as_ref()
                        .filter(|child| child.id() == script_node)
                        .map(|child| child.definition())
                }),
                _ => None,
            })
            .ok_or_else(|| unsupported(route.matrix, "modulation script binding"))?;
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("execution node address"))?;
        if authored.insert(script_node, id).is_some() {
            return Err(unsupported(script_node, "duplicate executable identity"));
        }
        let place = scripts::ScriptPlace::MatrixRow;
        pending_scripts.push((script_node, id, script_def, place));
    }
    // The amount of a row is a node that every source can move.
    for (matrix, row) in audible.rows {
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("modulation row address"))?;
        let identity = driven::row_identity(ns, matrix, row)?;
        let kind = IrNodeKind::ModulationAmount {
            settings: perty_engine::voice::ModulationAmountSettings {
                amount: driven::amount(graph, matrix, row),
            },
        };
        builder = builder.derived_node(id, identity, kind, ExecutionScope::Voice);
        if derived.insert(identity, id).is_some() {
            return Err(unsupported(matrix, "duplicate modulation row"));
        }
    }
    // Prepare active script sources early so we know every shared value they read.
    use perty_engine::oversampling::InstrumentRate;
    let rate = match instance.performance.oversampling {
        Oversampling::One => InstrumentRate::Base,
        Oversampling::Two => InstrumentRate::Double,
        Oversampling::Four => InstrumentRate::Quadruple,
    };
    let sample_rate = host.capabilities().sample_rate();
    let mut prepared_scripts = Vec::new();
    // Each shared value, and a module that reads it.
    let mut needed = BTreeMap::new();
    for route in &routes {
        if let modulation::RouteSource::Macro(source) = route.source {
            needed.entry(source.into()).or_insert(route.matrix);
        }
    }
    for (script_id, core_id, def, place) in pending_scripts {
        let script_rate = match def.domain() {
            perty_project::scripts::ScriptDomain::Control => sample_rate,
            _ => rate
                .effective(sample_rate)
                .ok_or_else(|| unsupported(script_id, "audio script effective sample rate"))?,
        };
        let prepared = scripts::prepare_source(script_id, def, script_rate, place)?;
        for input in prepared.inputs() {
            if let Some(source) = scripts::SharedSource::of_input(input) {
                needed.entry(source).or_insert(script_id);
            }
        }
        prepared_scripts.push((script_id, core_id, def, prepared));
    }
    let instance_owner = checked(LogicalInstrumentIdentity::new(ns, instance.id.as_u64()))?;
    let mut shared = scripts::SharedSources::new();
    for (source, reader) in needed {
        let (role, kind, scope) = source.node(instance_owner, snapshot, reader)?;
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("shared source node address"))?;
        let identity = checked(DerivedNodeIdentity::new(role))?;
        builder = builder.derived_node(id, identity, kind, scope);
        if derived.insert(identity, id).is_some() {
            return Err(unsupported(instance.id, "duplicate derived identity"));
        }
        shared.insert(source, id);
    }
    let core = |id: NodeId| {
        authored
            .get(&id)
            .copied()
            .ok_or_else(|| unsupported(id, "execution address"))
    };
    let late = order::late_cables(graph, &active);
    let is_stereo = |cable: &GraphEdge| {
        let source = graph.nodes.iter().find(|node| node.id == cable.from.node);
        source.is_some_and(|source| {
            scripts::is_stereo_output_port(&source.definition, cable.from.port.as_str())
        })
    };
    let mut sides = BTreeMap::new();
    let mut sums: Vec<((&GraphEndpoint, SignalDomain), CoreNode)> = Vec::new();
    // A Script reads its inputs itself, when it is compiled below.
    let mut script_inputs = scripts::ScriptInputs::new();
    for edge in graph
        .edges
        .iter()
        .filter(|edge| active.contains(&edge.from.node) && active.contains(&edge.to.node))
    {
        let source = graph
            .nodes
            .iter()
            .find(|node| node.id == edge.from.node)
            .ok_or_else(|| unsupported(edge.id, "source"))?;
        let outlet = edge.from.port.as_str();
        let side = scripts::output_side(&source.definition, outlet);
        let from = if let Some(side) = side {
            let node = match sides.get(&(source.id, outlet)) {
                Some(node) => *node,
                None => {
                    let node = CoreNode::new(next);
                    next = next
                        .checked_add(1)
                        .ok_or(Fault::Overflow("script side node address"))?;
                    builder = builder
                        .node(
                            node,
                            IrNodeKind::StereoToMono { side: Some(side) },
                            ExecutionScope::Voice,
                        )
                        .connect(
                            (core(source.id)?, PortId::FIRST),
                            (node, PortId::FIRST),
                            SignalDomain::Audio,
                        );
                    sides.insert((source.id, outlet), node);
                    node
                }
            };
            (node, PortId::FIRST)
        } else {
            let outlet = authored_outlet(&source.definition, outlet)
                .ok_or_else(|| unsupported(edge.id, "source port"))?;
            (core(source.id)?, outlet)
        };
        let target = graph
            .nodes
            .iter()
            .find(|node| node.id == edge.to.node)
            .ok_or_else(|| unsupported(edge.id, "target"))?;
        if matches!(source.definition, NodeDefinition::StereoOutput(_)) {
            return Err(unsupported(edge.id, "terminating output source"));
        }
        let domain = cables::transport(source, &simple);
        let input = match &target.definition {
            NodeDefinition::Script(script) => {
                if !scripts::validate_script_input_port(script, edge.to.port.as_str(), domain) {
                    return Err(unsupported(edge.id, "target port/domain"));
                }
                None
            }
            _ => {
                let port = cables::input(target, edge.to.port.as_str(), domain, &simple)
                    .ok_or_else(|| unsupported(edge.id, "target port/domain"))?;
                Some((core(edge.to.node)?, port))
            }
        };
        let connect = match late.contains(&edge.id) {
            true => GraphIrBuilder::connect_delayed,
            false => GraphIrBuilder::connect,
        };
        let script_input = (edge.to.node, edge.to.port.as_str());
        let arriving = (graph.edges.iter())
            .filter(|other| active.contains(&other.from.node) && other.to == edge.to);
        if arriving.clone().count() == 1 {
            if let Some(input) = input {
                builder = connect(builder, from, input, domain);
                continue;
            }
            // A Script names its sources and cannot say that one is late. A sum can.
            if !late.contains(&edge.id) {
                let input = scripts::ScriptInput {
                    from,
                    stereo: is_stereo(edge),
                    runs_ahead: scripts::is_prepass_signal_node(graph, source.id),
                };
                script_inputs.insert(script_input, input);
                continue;
            }
        }
        let key = (&edge.to, domain);
        let sum = match sums.iter().find(|(other, _)| *other == key) {
            Some((_, sum)) => *sum,
            None => {
                let sum = CoreNode::new(next);
                next = next
                    .checked_add(1)
                    .ok_or(Fault::Overflow("fan-in sum node address"))?;
                let stereo = domain == SignalDomain::Audio && arriving.clone().any(is_stereo);
                let kind = match domain {
                    SignalDomain::Audio if stereo => IrNodeKind::Mix,
                    SignalDomain::Audio => IrNodeKind::MonoSum,
                    SignalDomain::Control => IrNodeKind::ControlSum,
                    _ => return Err(unsupported(edge.id, "fan-in signal domain")),
                };
                builder = builder.node(sum, kind, ExecutionScope::Voice);
                let from = (sum, PortId::FIRST);
                if let Some(input) = input {
                    builder = builder.connect(from, input, domain);
                } else {
                    let input = scripts::ScriptInput {
                        from,
                        stereo,
                        runs_ahead: false,
                    };
                    script_inputs.insert(script_input, input);
                }
                sums.push((key, sum));
                sum
            }
        };
        builder = connect(builder, from, (sum, PortId::FIRST), domain);
    }
    // Compile and install every active standalone and hosted Script after fan-in sum synthesis.
    let players = driven::Players::new(snapshot, &authored, &derived);
    let mut script_prepass_safe: Vec<(NodeId, bool)> = Vec::new();
    for (script_id, core_id, def, prepared) in prepared_scripts {
        let (program, prepass_safe) = scripts::compile_script(
            scripts::ScriptGraph {
                snapshot,
                graph,
                players,
                shared: &shared,
                song: matches!(route, GraphRoute::Arrangement(_)),
                inputs: &script_inputs,
            },
            script_id,
            core_id,
            def,
            prepared,
        )?;
        script_prepass_safe.push((script_id, prepass_safe));
        builder = builder.script(program, ExecutionScope::Voice);
    }
    let prepass = |node: NodeId| {
        scripts::is_prepass_signal_node(graph, node)
            || (script_prepass_safe.iter()).any(|&(id, safe)| id == node && safe)
    };
    let identities;
    (builder, identities) = modulation::emit(builder, &routes, players, &shared, prepass)?;
    let outputs = outputs(graph)?;
    let is_control = |id| {
        let node = graph.nodes.iter().find(|node| node.id == id);
        node.is_some_and(|node| simple.drives_control(node))
    };
    if outputs.iter().any(|(node, _)| is_control(*node)) {
        return Err(unsupported(graph.id, "control output is not audio"));
    }
    let (mut previous, mut previous_port) = if let [(node, port)] = outputs[..] {
        (core(node)?, port)
    } else {
        let sum = CoreNode::new(next);
        let voice = CoreNode::new(
            next.checked_add(1)
                .ok_or(Fault::Overflow("voice sum node address"))?,
        );
        next = next
            .checked_add(2)
            .ok_or(Fault::Overflow("voice sum node address"))?;
        let role = DerivedNodeRole::InstrumentVoiceSum {
            owner: instance_owner,
        };
        let identity = checked(DerivedNodeIdentity::new(role))?;
        builder = builder
            .node(sum, IrNodeKind::Mix, ExecutionScope::Voice)
            // Meters read the voice here.
            .derived_node(
                voice,
                identity,
                IrNodeKind::StereoMonitor,
                ExecutionScope::Voice,
            )
            .connect(
                (sum, PortId::FIRST),
                (voice, PortId::FIRST),
                SignalDomain::Audio,
            );
        for (node, port) in outputs {
            builder = builder.connect(
                (core(node)?, port),
                (sum, PortId::FIRST),
                SignalDomain::Audio,
            );
        }
        if derived.insert(identity, voice).is_some() {
            return Err(unsupported(instance.id, "duplicate derived identity"));
        }
        (voice, PortId::FIRST)
    };
    let gate_address = core(gate)?;
    let patch_owner = checked(LogicalPatchIdentity::new(ns, instance.patch.id.as_u64()))?;
    let channel_owner = checked(LogicalChannelIdentity::new(
        ns,
        instance.channel.id.as_u64(),
    ))?;
    let master_owner = checked(LogicalBusIdentity::new(ns, data.master.id.as_u64()))?;
    for stage in route.stages(policy) {
        if let (PerformanceStage::TrackMix, GraphRoute::Arrangement(binding)) = (stage, route)
            && binding.shares_instrument()
        {
            // Every voice runs into one gate per track. The gate of the note's own track
            // lets it through, so each track has its own mix before the shared effects.
            let sum = CoreNode::new(next);
            next = next
                .checked_add(1)
                .ok_or(Fault::Overflow("track sum node address"))?;
            builder = builder.node(sum, IrNodeKind::Mix, ExecutionScope::InstrumentInstance);
            // The order of the sum must not follow the order of the project.
            let mut tracks: Vec<_> = binding.tracks().collect();
            tracks.sort_unstable_by_key(|track| track.id);
            for track in tracks {
                let gate = CoreNode::new(next);
                let mix = CoreNode::new(
                    next.checked_add(1)
                        .ok_or(Fault::Overflow("track mix node address"))?,
                );
                next = next
                    .checked_add(2)
                    .ok_or(Fault::Overflow("track mix node address"))?;
                let (identity, kind) = track_mix(ns, track)?;
                builder = builder
                    .node(
                        gate,
                        IrNodeKind::LaneGate {
                            lane: track_lane(snapshot, track)?,
                        },
                        ExecutionScope::Voice,
                    )
                    .derived_node(mix, identity, kind, ExecutionScope::Voice)
                    .connect(
                        (previous, previous_port),
                        (gate, PortId::FIRST),
                        SignalDomain::Audio,
                    )
                    .connect(
                        (gate, PortId::FIRST),
                        (mix, PortId::FIRST),
                        SignalDomain::Audio,
                    )
                    .connect(
                        (mix, PortId::FIRST),
                        (sum, PortId::FIRST),
                        SignalDomain::Audio,
                    );
                if derived.insert(identity, mix).is_some() {
                    return Err(unsupported(track.id, "duplicate derived identity"));
                }
            }
            previous = sum;
            previous_port = PortId::FIRST;
            continue;
        }
        let (role, kind, scope) = match stage {
            PerformanceStage::PatchTrim => (
                DerivedNodeRole::PatchOutputTrim { owner: patch_owner },
                IrNodeKind::Trim {
                    level: amplitude(instance.patch.output_trim.as_gain().as_f32())?,
                },
                ExecutionScope::Voice,
            ),
            PerformanceStage::Velocity => (
                DerivedNodeRole::InstrumentVelocity {
                    owner: instance_owner,
                },
                IrNodeKind::StereoVelocityScaler {
                    sensitivity: instance
                        .performance
                        .velocity_amp_sensitivity
                        .as_normalized(),
                },
                ExecutionScope::Voice,
            ),
            PerformanceStage::TrackMix => {
                let GraphRoute::Arrangement(binding) = route else {
                    return Err(unsupported(instance.id, "audition track mix"));
                };
                let track = (binding.tracks().next())
                    .ok_or_else(|| unsupported(instance.id, "source track"))?;
                let (identity, kind) = track_mix(ns, track)?;
                (identity.role(), kind, ExecutionScope::Voice)
            }
            PerformanceStage::InstanceTrim => (
                DerivedNodeRole::InstanceTrim {
                    owner: instance_owner,
                },
                IrNodeKind::Trim {
                    level: amplitude(instance.trim.as_gain().as_f32())?,
                },
                ExecutionScope::InstrumentInstance,
            ),
            PerformanceStage::ChannelMix => (
                DerivedNodeRole::ChannelMix {
                    owner: channel_owner,
                },
                IrNodeKind::Channel {
                    fader: amplitude(instance.channel.mix.volume.as_normalized().as_f32())?,
                    pan: instance.channel.mix.pan.as_bipolar(),
                    muted: instance.channel.mix.mute,
                },
                ExecutionScope::Channel(ChannelTag::new(0)),
            ),
            PerformanceStage::ChannelLimiter => (
                DerivedNodeRole::ChannelLimiter {
                    owner: channel_owner,
                },
                IrNodeKind::SoftClip,
                ExecutionScope::Channel(ChannelTag::new(0)),
            ),
            PerformanceStage::MasterFader => (
                DerivedNodeRole::MasterFader {
                    owner: master_owner,
                },
                if matches!(route, GraphRoute::Arrangement(_))
                    && mod_grids::targets_master_volume_runtime(snapshot)
                {
                    IrNodeKind::MasterGain { level: master_gain }
                } else {
                    IrNodeKind::Trim { level: master_gain }
                },
                ExecutionScope::Global,
            ),
            PerformanceStage::MasterLimiter => (
                DerivedNodeRole::MasterLimiter {
                    owner: master_owner,
                },
                IrNodeKind::HardClamp,
                ExecutionScope::Global,
            ),
            PerformanceStage::MasterMonitor => (
                DerivedNodeRole::MasterMonitor {
                    owner: master_owner,
                },
                IrNodeKind::StereoMonitor,
                ExecutionScope::Global,
            ),
            PerformanceStage::Output => (
                DerivedNodeRole::GraphOutput {
                    owner: checked(LogicalGraphIdentity::new(
                        ns,
                        data.master.effects.id.as_u64(),
                    ))?,
                },
                IrNodeKind::Output,
                ExecutionScope::Global,
            ),
        };
        if matches!(role, DerivedNodeRole::ChannelMix { .. }) {
            (builder, previous) =
                channel_effects.emit(builder, previous, &mut next, &mut authored)?;
        }
        if matches!(role, DerivedNodeRole::MasterFader { .. }) {
            (builder, previous) =
                master_effects.emit(builder, previous, &mut next, &mut authored)?;
        }
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("derived node address"))?;
        let identity = checked(DerivedNodeIdentity::new(role))?;
        builder = builder.derived_node(id, identity, kind, scope).connect(
            (previous, previous_port),
            (id, PortId::FIRST),
            SignalDomain::Audio,
        );
        if derived.insert(identity, id).is_some() {
            return Err(unsupported(instance.id, "duplicate derived identity"));
        }
        previous = id;
        previous_port = PortId::FIRST;
    }
    if instance.performance.sidechain.as_ref().is_some_and(|tap| {
        tap.owner == perty_project::document::AudioTapOwner::Channel(instance.channel.id)
    }) {
        builder = effects::connect_detectors(
            builder,
            snapshot,
            instance,
            &authored,
            &derived,
            effects::Detectors::Instrument,
            &mut dispositions,
        )?;
    }
    // Keys and loops play no lanes.
    if matches!(route, GraphRoute::Arrangement(_)) {
        builder = automation::declare(builder, snapshot, &authored, &derived)?;
    }
    let voices = route.voices();
    let mut declarations = match route {
        GraphRoute::Arrangement(_) => declarations(voices, stealing_policy(instance)?),
        GraphRoute::Audition(_) => {
            let capacity = HeldNoteCount::measured(voices.get());
            let producers = vec![NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: capacity,
                simultaneous_holds: EventCount::measured(voices.get()),
            }];
            PlanDeclarations {
                note_producers: producers,
                held_notes: capacity,
                voices_per_instrument: voices,
                stealing: stealing_policy(instance)?,
                ..PlanDeclarations::default()
            }
        }
    };
    if builder.needs_delay_clock() {
        declarations.delay_clock = Some(std::sync::Arc::new(sources::tempo(
            snapshot,
            host,
            limits.clock,
        )?));
    }
    let instrument_glide = instance
        .performance
        .glide_override
        .unwrap_or(data.default_glide);
    let ir = checked(
        builder
            .instrument_performance(
                ExecutionScope::Voice,
                prepared_tuning,
                instrument_glide.as_seconds(),
                rate,
                voice_allocation(instance),
            )
            .declaring(declarations)
            .build(),
    )?;
    let mut lowered_nodes = Vec::new();
    for node in ir.nodes() {
        lowered_nodes.push(*node);
    }
    let mut lowered_edges = Vec::new();
    for edge in ir.edges() {
        lowered_edges.push(*edge);
    }
    if identities.len() != ir.modulations().len() {
        return Err(unsupported(graph.id, "modulation record count"));
    }
    let mut modulations = Vec::new();
    for (identity, ir) in identities.into_iter().zip(ir.modulations()) {
        modulations.push(LoweredModulation::new(identity, *ir));
    }
    let mut matrices = BTreeSet::new();
    for route in &routes {
        matrices.insert(route.matrix);
    }
    dispositions.push(Disposition::UnqualifiedWholePerformance);
    if let Some(disposition) = stealing_disposition(instance) {
        dispositions.push(disposition);
    }
    for disposition in channel_effects
        .dispositions()
        .iter()
        .chain(master_effects.dispositions())
    {
        dispositions.push(disposition.clone());
    }
    for node in matrices.iter().copied() {
        dispositions.push(Disposition::ModulationContainer(node));
    }
    for node in graph
        .nodes
        .iter()
        .filter(|node| !active.contains(&node.id) && !matrices.contains(&node.id))
    {
        dispositions.push(Disposition::InertNode(node.id));
    }
    Ok(GraphIrProduct {
        ir,
        gate: gate_address,
        gate_source: gate,
        authored,
        derived,
        lowered_nodes,
        lowered_edges,
        modulations,
        dispositions,
    })
}
