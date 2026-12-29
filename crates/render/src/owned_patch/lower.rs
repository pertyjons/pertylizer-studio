//! Lowers one instrument graph.
use super::*;
use perty_project::voice_signals::{ControlMixers, resolve_control_mixers};

struct VoiceKinds(NativeBindings<NodeId, Option<IrNodeKind>>);

impl ControlMixers for VoiceKinds {
    type Error = Fault;

    fn contains_control_mixer(&self, id: NodeId) -> bool {
        matches!(self.0.get(&id), Some(Some(IrNodeKind::ControlMixer { .. })))
    }

    fn promote(&mut self, id: NodeId) -> Result<()> {
        let Some(Some(IrNodeKind::Mixer { settings })) = self.0.get(&id).copied() else {
            return Err(unsupported(id, "mixer binding"));
        };
        let _previous = self
            .0
            .insert(id, Some(IrNodeKind::ControlMixer { settings }))?;
        Ok(())
    }
}

pub(super) fn active_nodes(
    graph: &GraphDefinition,
    limits: &NativeLimits,
) -> Result<NativeSet<NodeId>> {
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
    let output = graph
        .output
        .as_ref()
        .ok_or_else(|| unsupported(graph.id, "missing graph output"))?;
    if graph
        .nodes
        .iter()
        .find(|n| n.id == output.node)
        .and_then(|n| authored_outlet(&n.definition, output.port.as_str()))
        .is_none()
    {
        return Err(unsupported(graph.id, "output port"));
    }
    // Note routing is an undirected voice-island property, including side branches.
    let mut active = NativeSet::prepare(BindingEntries::new(graph.nodes.len()), "active nodes")?;
    active.insert(output.node)?;
    loop {
        let before = active.len();
        for edge in &graph.edges {
            if active.contains(&edge.from.node) || active.contains(&edge.to.node) {
                active.insert(edge.from.node)?;
                active.insert(edge.to.node)?;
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
    active: &NativeSet<NodeId>,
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
                attack_curve: checked(BipolarValue::new(env.attack_curve.as_f32()))?,
                decay_curve: checked(BipolarValue::new(env.decay_curve.as_f32()))?,
                release_curve: checked(BipolarValue::new(env.release_curve.as_f32()))?,
            };
            IrNodeKind::Envelope {
                attack: checked(Seconds::new(env.attack.as_seconds().as_f32()))?,
                decay: checked(Seconds::new(env.decay.as_seconds().as_f32()))?,
                sustain: unit(env.sustain.as_normalized().as_f32())?,
                release: checked(Seconds::new(env.release.as_seconds().as_f32()))?,
                velocity_sensitivity: unit(env.velocity_sensitivity.as_normalized().as_f32())?,
                shaping,
            }
        }
        NodeDefinition::Amplifier(amp) => IrNodeKind::VoiceAmplifier {
            level: amplitude(amp.level.as_gain().as_f32())?,
            pan: pan(amp.pan.as_f32())?,
            cv_bipolar: amp.cv_bipolar,
        },
        _ => return native_kinds::kind(node, transport),
    }))
}

fn track_mix(
    ns: CoreNamespace,
    track: &InstrumentTrack,
) -> Result<(DerivedNodeIdentity, IrNodeKind)> {
    let owner = checked(LogicalTrackIdentity::new(ns, track.id.as_u64()))?;
    Ok((
        checked(DerivedNodeIdentity::new(
            DerivedNodeRole::TrackPerformanceMix { owner },
        ))?,
        IrNodeKind::Balance {
            level: amplitude(track.mix.volume.as_normalized().as_f32())?,
            pan: pan(track.mix.pan.as_f32())?,
            muted: track.mix.mute,
        },
    ))
}

pub(super) struct GraphProduct<Target = NoteSlot> {
    pub(super) plan: CompiledPlan,
    pub(super) target: Target,
    pub(super) authored: NativeBindings<NodeId, CoreNode>,
    pub(super) derived: NativeBindings<DerivedNodeIdentity, CoreNode>,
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
    pub(super) authored: NativeBindings<NodeId, CoreNode>,
    pub(super) derived: NativeBindings<DerivedNodeIdentity, CoreNode>,
    pub(super) lowered_nodes: Vec<IrNode>,
    pub(super) lowered_edges: Vec<perty_engine::ir::IrEdge>,
    pub(super) modulations: Vec<LoweredModulation>,
    pub(super) dispositions: Vec<Disposition>,
}

pub(super) fn lower_graph_ir<'a>(
    snapshot: &ProjectSnapshot,
    route: impl Into<GraphRoute<'a>>,
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
) -> Result<GraphIrProduct> {
    check_pcm_profile(host, limits)?;
    let route = route.into();
    let data = snapshot.document().data();
    let instance = route.instance();
    let graph = &instance.patch.graph;
    let binding_quote = BindingTableQuote::for_binding(snapshot, route, limits, policy)?;
    let auxiliary_quote = GraphAuxiliaryStorageQuote::for_binding(snapshot, route)?;
    let graph_quote = NativeGraphArrayStorageQuote::for_binding(snapshot, route, policy)?;
    let core_quote = NativeCoreStorageQuote::for_binding(snapshot, route, graph_quote)?;
    validate_settings(snapshot, instance, host)?;
    let allow_runtime_mod_grids = matches!(route, GraphRoute::Arrangement(_));
    let (master_gain, master_disposition) =
        master_gain_for_route(snapshot, allow_runtime_mod_grids)?;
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
    let mut active = active_nodes(graph, limits)?;
    auxiliary_quote.validate_active(&active)?;
    let routes = modulation::routes(graph, &mut active, namespace(snapshot), limits, extra_edges)?;
    let mut nodes =
        source_storage::reserve(graph_quote.reference_entries(), "active node references")?;
    for node in &graph.nodes {
        if active.contains(&node.id) {
            source_storage::push(&mut nodes, node, "active node references")?;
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
    let mut simple =
        NativeBindings::prepare(BindingEntries::new(nodes.len()), "simple node kinds")?;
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
                    settings.tempo = clock_tempo(&data.transport, node.id)?;
                }
                if let IrNodeKind::RandomGates { settings } = &mut k {
                    settings.tempo = clock_tempo(&data.transport, node.id)?;
                }
                if let IrNodeKind::TuringMachine { settings } = &mut k {
                    settings.tempo = clock_tempo(&data.transport, node.id)?;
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
        if simple.insert(node.id, kind)?.is_some() {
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
    let mut builder = GraphIr::builder_with_storage(graph_quote.ir_quote().shape())?;
    let mut authored = NativeBindings::prepare(binding_quote.authored, "authored node bindings")?;
    let mut derived = NativeBindings::prepare(binding_quote.derived, "derived node bindings")?;
    let mut next = 1_u32;
    let mut bank = SamplerResourceBank::new(snapshot, limits.pcm);
    let mut map_index = 0_u32;
    let mut pending_scripts: Vec<(NodeId, CoreNode, &perty_project::scripts::ScriptDefinition)> =
        Vec::new();
    for node in &nodes {
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("execution node address"))?;
        if authored.insert(node.id, id)?.is_some() {
            return Err(unsupported(node.id, "duplicate executable identity"));
        }
        if let NodeDefinition::Script(script_def) = &node.definition {
            pending_scripts.push((node.id, id, script_def));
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
        if authored.insert(script_node, id)?.is_some() {
            return Err(unsupported(script_node, "duplicate executable identity"));
        }
        pending_scripts.push((script_node, id, script_def));
    }
    // Prepare active script sources early so we know every MacroSource they reference.
    use perty_engine::oversampling::InstrumentRate;
    let rate = match instance.performance.oversampling {
        Oversampling::One => InstrumentRate::Base,
        Oversampling::Two => InstrumentRate::Double,
        Oversampling::Four => InstrumentRate::Quadruple,
    };
    let sample_rate = host.capabilities().sample_rate();
    let mut prepared_scripts = Vec::new();
    let mut needed_macros = [false; 6];
    for route in &routes {
        if let modulation::RouteSource::Macro(macro_source) = route.source {
            needed_macros[scripts::macro_index(macro_source)] = true;
        }
    }
    for (script_id, core_id, def) in pending_scripts {
        let script_rate = match def.domain() {
            perty_project::scripts::ScriptDomain::Control => sample_rate,
            _ => rate
                .effective(sample_rate)
                .ok_or_else(|| unsupported(script_id, "audio script effective sample rate"))?,
        };
        let prepared = scripts::prepare_source(script_id, def, script_rate)?;
        for input in prepared.inputs() {
            if let perty_script::compile::SourceInput::Macro(m) = input {
                needed_macros[scripts::macro_index(scripts::map_script_macro(*m))] = true;
            }
        }
        prepared_scripts.push((script_id, core_id, def, prepared));
    }
    // Synthesize deduplicated derived NoteSource / Controller nodes in canonical order.
    let instance_owner = checked(LogicalInstrumentIdentity::new(ns, instance.id.as_u64()))?;
    let mut macro_nodes: [Option<CoreNode>; 6] = [None; 6];
    for macro_source in scripts::ALL_MACROS {
        let idx = scripts::macro_index(macro_source);
        if !needed_macros[idx] {
            continue;
        }
        let (role, kind, scope) = scripts::macro_role_kind_scope(instance_owner, macro_source);
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("derived macro node address"))?;
        let identity = checked(DerivedNodeIdentity::new(role))?;
        builder = builder.derived_node(id, identity, kind, scope);
        if derived.insert(identity, id)?.is_some() {
            return Err(unsupported(instance.id, "duplicate derived identity"));
        }
        macro_nodes[idx] = Some(id);
    }
    let core = |id: NodeId| {
        authored
            .get(&id)
            .copied()
            .ok_or_else(|| unsupported(id, "execution address"))
    };
    let mut fan_in_sums: Vec<((CoreNode, PortId, SignalDomain), CoreNode)> = Vec::new();
    let mut script_input_sums: Vec<((NodeId, &str), CoreNode)> = Vec::new();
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
        let outlet = authored_outlet(&source.definition, edge.from.port.as_str())
            .ok_or_else(|| unsupported(edge.id, "source port"))?;
        let target = graph
            .nodes
            .iter()
            .find(|node| node.id == edge.to.node)
            .ok_or_else(|| unsupported(edge.id, "target"))?;
        if matches!(source.definition, NodeDefinition::StereoOutput(_)) {
            return Err(unsupported(edge.id, "terminating output source"));
        }
        let domain = cables::transport(source, &simple);
        if let NodeDefinition::Script(script_def) = &target.definition {
            if !scripts::validate_script_input_port(script_def, edge.to.port.as_str(), domain) {
                return Err(unsupported(edge.id, "target port/domain"));
            }
            let fan_in = graph
                .edges
                .iter()
                .filter(|candidate| {
                    active.contains(&candidate.from.node) && candidate.to == edge.to
                })
                .count()
                > 1;
            if fan_in {
                let key = (edge.to.node, edge.to.port.as_str());
                let sum_id = if let Some(&(_, existing)) =
                    script_input_sums.iter().find(|&&(k, _)| k == key)
                {
                    existing
                } else {
                    let sum_id = CoreNode::new(next);
                    next = next
                        .checked_add(1)
                        .ok_or(Fault::Overflow("fan-in sum node address"))?;
                    let sum_kind = match domain {
                        SignalDomain::Audio => IrNodeKind::MonoSum,
                        SignalDomain::Control => IrNodeKind::ControlSum,
                        _ => return Err(unsupported(edge.id, "fan-in signal domain")),
                    };
                    builder = builder.node(sum_id, sum_kind, ExecutionScope::Voice);
                    script_input_sums.push((key, sum_id));
                    sum_id
                };
                builder = builder.connect(
                    (core(edge.from.node)?, outlet),
                    (sum_id, PortId::FIRST),
                    domain,
                );
            }
            // Standalone Script single input cables (or fan-in sums) are bound inside `builder.script`.
            continue;
        }
        let port = cables::input(target, edge.to.port.as_str(), domain, &simple)
            .ok_or_else(|| unsupported(edge.id, "target port/domain"))?;
        let target_core = core(edge.to.node)?;
        let fan_in = graph
            .edges
            .iter()
            .filter(|candidate| active.contains(&candidate.from.node) && candidate.to == edge.to)
            .count()
            > 1;
        if fan_in {
            let key = (target_core, port, domain);
            let sum_id = if let Some(&(_, existing)) = fan_in_sums.iter().find(|&&(k, _)| k == key)
            {
                existing
            } else {
                let sum_id = CoreNode::new(next);
                next = next
                    .checked_add(1)
                    .ok_or(Fault::Overflow("fan-in sum node address"))?;
                let sum_kind = match domain {
                    SignalDomain::Audio => IrNodeKind::MonoSum,
                    SignalDomain::Control => IrNodeKind::ControlSum,
                    _ => return Err(unsupported(edge.id, "fan-in signal domain")),
                };
                builder = builder
                    .node(sum_id, sum_kind, ExecutionScope::Voice)
                    .connect((sum_id, PortId::FIRST), (target_core, port), domain);
                fan_in_sums.push((key, sum_id));
                sum_id
            };
            builder = builder.connect(
                (core(edge.from.node)?, outlet),
                (sum_id, PortId::FIRST),
                domain,
            );
        } else {
            builder = builder.connect((core(edge.from.node)?, outlet), (target_core, port), domain);
        }
    }
    // Compile and install every active standalone and hosted Script after fan-in sum synthesis.
    let mut script_prepass_safe: Vec<(NodeId, bool)> = Vec::new();
    for (script_id, core_id, def, prepared) in prepared_scripts {
        let (program, prepass_safe) = scripts::compile_script(
            scripts::ScriptGraph {
                snapshot,
                graph,
                active: &active,
                authored: &authored,
                macros: &macro_nodes,
                script_input_sums: &script_input_sums,
            },
            script_id,
            core_id,
            def,
            prepared,
        )?;
        script_prepass_safe.push((script_id, prepass_safe));
        builder = builder.script(program, ExecutionScope::Voice);
    }
    // Track already-emitted `CurrentQuantum` routes on the stack (zero heap allocation)
    // so cyclic modulator routes automatically fall back to `PreviousQuantum`.
    const MAX_TRACKED_ROUTES: usize = 256;
    if routes.len() > MAX_TRACKED_ROUTES {
        return Err(Fault::Overflow("modulation cycle tracking routes"));
    }
    let mut current_quantum = [false; MAX_TRACKED_ROUTES];
    let creates_current_cycle = |routes: &[modulation::Route],
                                 is_current: &[bool],
                                 src: NodeId,
                                 dst: NodeId|
     -> Result<bool> {
        if src == dst {
            return Ok(true);
        }
        let mut frontier = [dst; MAX_TRACKED_ROUTES];
        let mut len = 1_usize;
        let mut cursor = 0_usize;
        while cursor < len {
            let cur = frontier[cursor];
            cursor += 1;
            for (prev, &emitted) in routes.iter().zip(is_current.iter()) {
                if !emitted {
                    continue;
                }
                let Some(from) = prev.signal_source_node() else {
                    continue;
                };
                if from == cur {
                    let to = prev.target;
                    if to == src {
                        return Ok(true);
                    }
                    if !frontier[..len].contains(&to) {
                        if len >= frontier.len() {
                            return Err(Fault::Overflow("modulation cycle search frontier"));
                        }
                        frontier[len] = to;
                        len += 1;
                    }
                }
            }
        }
        Ok(false)
    };
    for (route_index, route) in routes.iter().enumerate() {
        match route.source {
            modulation::RouteSource::Signal { node, port } => {
                let prepass_source = scripts::is_prepass_signal_node(graph, node)
                    || script_prepass_safe
                        .iter()
                        .any(|&(id, safe)| id == node && safe);
                let timing = if prepass_source
                    && !creates_current_cycle(
                        &routes[..route_index],
                        &current_quantum[..route_index],
                        node,
                        route.target,
                    )? {
                    current_quantum[route_index] = true;
                    perty_engine::ir::ModulationTiming::CurrentQuantum
                } else {
                    perty_engine::ir::ModulationTiming::PreviousQuantum
                };
                builder = builder.modulate_with_timing(
                    (core(node)?, port),
                    (core(route.target)?, route.parameter),
                    route.depth,
                    timing,
                );
            }
            modulation::RouteSource::Macro(macro_source) => {
                let macro_core = macro_nodes[scripts::macro_index(macro_source)]
                    .ok_or_else(|| unsupported(route.matrix, "modulation macro binding"))?;
                builder = builder.modulate_with_timing(
                    (macro_core, PortId::FIRST),
                    (core(route.target)?, route.parameter),
                    route.depth,
                    perty_engine::ir::ModulationTiming::CurrentQuantum,
                );
            }
            modulation::RouteSource::Parameter {
                node,
                parameter,
                read,
            } => {
                builder = builder.modulate_from_parameter(
                    (core(node)?, parameter),
                    read,
                    (core(route.target)?, route.parameter),
                    route.depth,
                );
            }
            modulation::RouteSource::HostedScript { script_node } => {
                let prepass_source = script_prepass_safe
                    .iter()
                    .any(|&(id, safe)| id == script_node && safe);
                let timing = if prepass_source
                    && !creates_current_cycle(
                        &routes[..route_index],
                        &current_quantum[..route_index],
                        script_node,
                        route.target,
                    )? {
                    current_quantum[route_index] = true;
                    perty_engine::ir::ModulationTiming::CurrentQuantum
                } else {
                    perty_engine::ir::ModulationTiming::PreviousQuantum
                };
                builder = builder.modulate_with_timing(
                    (core(script_node)?, PortId::FIRST),
                    (core(route.target)?, route.parameter),
                    route.depth,
                    timing,
                );
            }
        }
    }
    let endpoint = graph
        .output
        .as_ref()
        .ok_or_else(|| unsupported(graph.id, "output"))?;
    let endpoint_is_control = graph
        .nodes
        .iter()
        .find(|node| node.id == endpoint.node)
        .is_some_and(|node| simple.drives_control(node));
    if endpoint_is_control {
        return Err(unsupported(graph.id, "control output is not audio"));
    }
    let mut previous = core(endpoint.node)?;
    let mut previous_port = graph
        .nodes
        .iter()
        .find(|n| n.id == endpoint.node)
        .and_then(|n| authored_outlet(&n.definition, endpoint.port.as_str()))
        .ok_or_else(|| unsupported(graph.id, "output port"))?;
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
                if derived.insert(identity, mix)?.is_some() {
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
                    sensitivity: unit(
                        instance
                            .performance
                            .velocity_amp_sensitivity
                            .as_normalized()
                            .as_f32(),
                    )?,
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
                    pan: pan(instance.channel.mix.pan.as_f32())?,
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
                if allow_runtime_mod_grids && mod_grids::targets_master_volume_runtime(snapshot) {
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
        if derived.insert(identity, id)?.is_some() {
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
        )?;
    }
    let voices = route.voices();
    let mut declarations = match route {
        GraphRoute::Arrangement(_) => declarations(voices, stealing_policy(instance)?)?,
        GraphRoute::Audition(_) => {
            let capacity = HeldNoteCount::measured(voices.get());
            let mut producers =
                source_storage::reserve(SourceStorageEntries::new(1), "audition producer")?;
            source_storage::push(
                &mut producers,
                NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: capacity,
                    simultaneous_holds: EventCount::measured(voices.get()),
                },
                "audition producer",
            )?;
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
    let prepared_glide = checked(perty_engine::quantities::Seconds::new(
        instrument_glide.as_seconds().as_f32(),
    ))?;
    let ir = ir_storage::checked_ir(
        builder
            .instrument_performance(
                ExecutionScope::Voice,
                prepared_tuning,
                prepared_glide,
                rate,
                voice_allocation(instance),
            )
            .declaring(declarations)
            .build(),
    )?;
    core_quote.check_graph(&ir)?;
    let mut lowered_nodes = source_storage::reserve(graph_quote.node_entries(), "lowered nodes")?;
    for node in ir.nodes() {
        source_storage::push(&mut lowered_nodes, *node, "lowered nodes")?;
    }
    let mut lowered_edges = source_storage::reserve(graph_quote.edge_entries(), "lowered edges")?;
    for edge in ir.edges() {
        source_storage::push(&mut lowered_edges, *edge, "lowered edges")?;
    }
    if routes.len() != ir.modulations().len() {
        return Err(unsupported(graph.id, "modulation record count"));
    }
    let mut modulations =
        source_storage::reserve(graph_quote.modulation_entries(), "lowered modulations")?;
    for (route, ir) in routes.iter().zip(ir.modulations()) {
        source_storage::push(
            &mut modulations,
            LoweredModulation::new(route.identity, *ir),
            "lowered modulations",
        )?;
    }
    let mut matrices = NativeSet::prepare(
        BindingEntries::new(graph.nodes.len()),
        "modulation matrices",
    )?;
    for route in &routes {
        matrices.insert(route.matrix)?;
    }
    let mut dispositions =
        source_storage::reserve(graph_quote.disposition_entries(), "graph dispositions")?;
    source_storage::push(
        &mut dispositions,
        Disposition::UnqualifiedWholePerformance,
        "graph dispositions",
    )?;
    if let Some(disposition) = stealing_disposition(instance) {
        source_storage::push(&mut dispositions, disposition, "graph dispositions")?;
    }
    if let Some(disposition) = master_disposition {
        source_storage::push(&mut dispositions, disposition, "graph dispositions")?;
    }
    for disposition in channel_effects
        .dispositions()
        .iter()
        .chain(master_effects.dispositions())
    {
        source_storage::push(&mut dispositions, disposition.clone(), "graph dispositions")?;
    }
    for node in matrices.iter().copied() {
        source_storage::push(
            &mut dispositions,
            Disposition::ModulationContainer(node),
            "graph dispositions",
        )?;
    }
    for node in graph
        .nodes
        .iter()
        .filter(|node| !active.contains(&node.id) && !matrices.contains(&node.id))
    {
        source_storage::push(
            &mut dispositions,
            Disposition::InertNode(node.id),
            "graph dispositions",
        )?;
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
