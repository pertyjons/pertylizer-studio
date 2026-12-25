//! Complete e4d516ee native lowerer, only function name/visibility changed.
use super::*;
pub(super) fn lower_graph_original(
    snapshot: &ProjectSnapshot,
    binding: &Binding<'_>,
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
    ownership: VoiceOwnership,
) -> Result<GraphProduct> {
    let data = snapshot.document().data();
    let instance = binding.instance;
    let graph = &instance.patch.graph;
    let binding_quote = BindingTableQuote::for_binding(snapshot, binding, limits, policy)?;
    let auxiliary_quote = GraphAuxiliaryStorageQuote::for_binding(snapshot, binding)?;
    let graph_quote =
        NativeGraphArrayStorageQuote::for_binding(snapshot, binding, policy, ownership)?;
    require_no_stealing(instance)?;
    validate_settings(snapshot, instance, host)?;
    let (master_gain, master_disposition) = master_gain(snapshot)?;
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
    let mut simple =
        NativeBindings::prepare(BindingEntries::new(nodes.len()), "simple node kinds")?;
    let mut gate = None;
    for node in &nodes {
        let kind = simple_kind(node)?
            .map(|mut k| {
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
        if matches!(kind, Some(IrNodeKind::Envelope { .. })) && gate.replace(node.id).is_some() {
            return Err(unsupported(graph.id, "multiple playable targets"));
        }
        if simple.insert(node.id, kind)?.is_some() {
            return Err(unsupported(node.id, "duplicate executable identity"));
        }
    }
    let gate = gate.ok_or_else(|| unsupported(graph.id, "missing authored playable target"))?;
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
    let mut next = 1_u32;
    let mut bank = SamplerResourceBank::new(snapshot, limits.pcm);
    let mut map_index = 0_u32;
    for node in &nodes {
        let id = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("execution node address"))?;
        let kind = match &node.definition {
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
                .get(&node.id)
                .copied()
                .flatten()
                .ok_or_else(|| unsupported(node.id, "prepared kind"))?,
        };
        let logical = checked(LogicalNodeIdentity::new(ns, node.id.as_u64()))?;
        builder = builder.logical_node(id, logical, kind, ExecutionScope::Voice);
        if authored.insert(node.id, id)?.is_some() {
            return Err(unsupported(node.id, "duplicate executable identity"));
        }
    }
    for sample in bank.samples() {
        builder = builder.sample(sample.clone());
    }
    let core = |id: NodeId| {
        authored
            .get(&id)
            .copied()
            .ok_or_else(|| unsupported(id, "execution address"))
    };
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
        if matches!(source.definition, NodeDefinition::Lfo(_))
            || matches!(target.definition, NodeDefinition::Lfo(_))
        {
            return Err(unsupported(edge.id, "direct LFO cable"));
        }
        if matches!(source.definition, NodeDefinition::StereoOutput(_)) {
            return Err(unsupported(edge.id, "terminating output source"));
        }
        let domain = if matches!(
            source.definition,
            NodeDefinition::Envelope(_)
                | NodeDefinition::EnvelopeFollower(_)
                | NodeDefinition::Euclidean(_)
                | NodeDefinition::RandomGates(_)
                | NodeDefinition::TuringMachine(_)
                | NodeDefinition::BeatDetector(_)
                | NodeDefinition::PitchTracker(_)
                | NodeDefinition::ChaoticOsc(_)
                | NodeDefinition::KineticModulator(_)
                | NodeDefinition::DriftGenerator(_)
        ) {
            SignalDomain::Control
        } else {
            SignalDomain::Audio
        };
        let port = match (&target.definition, edge.to.port.as_str(), domain) {
            (NodeDefinition::Amplifier(_), "cv", SignalDomain::Control) => {
                perty_engine::node::AMPLIFIER_CONTROL
            }
            (
                NodeDefinition::PadSynth(_)
                | NodeDefinition::SubOscillator(_)
                | NodeDefinition::AmFormant(_),
                "pitch_cv",
                SignalDomain::Control,
            ) => PortId::new(0),
            (
                NodeDefinition::SubOscillator(_) | NodeDefinition::MechanicalNoise(_),
                "level_cv",
                SignalDomain::Control,
            ) => PortId::new(1),
            (NodeDefinition::AdditiveOsc(_), "freq_cv", SignalDomain::Control) => PortId::new(0),
            (
                NodeDefinition::AmFormant(_) | NodeDefinition::FormantFilter(_),
                "vowel_cv",
                SignalDomain::Control,
            ) => PortId::new(1),
            (NodeDefinition::MechanicalNoise(_), "trigger", SignalDomain::Control) => {
                PortId::new(0)
            }
            (
                NodeDefinition::RingMod(_)
                | NodeDefinition::LadderFilter(_)
                | NodeDefinition::FormantFilter(_)
                | NodeDefinition::BodyResonance(_)
                | NodeDefinition::EnvelopeFollower(_)
                | NodeDefinition::Filter(_)
                | NodeDefinition::Amplifier(_)
                | NodeDefinition::StereoOutput(_),
                "in",
                SignalDomain::Audio,
            ) => PortId::new(0),
            (NodeDefinition::RingMod(_), "freq_cv", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::VectorMixer(_), "in_a", SignalDomain::Audio) => PortId::new(0),
            (NodeDefinition::VectorMixer(_), "in_b", SignalDomain::Audio) => PortId::new(1),
            (NodeDefinition::VectorMixer(_), "in_c", SignalDomain::Audio) => PortId::new(2),
            (NodeDefinition::VectorMixer(_), "in_d", SignalDomain::Audio) => PortId::new(3),
            (NodeDefinition::VectorMixer(_), "x_cv", SignalDomain::Control) => PortId::new(4),
            (NodeDefinition::VectorMixer(_), "y_cv", SignalDomain::Control) => PortId::new(5),
            (
                NodeDefinition::LadderFilter(_) | NodeDefinition::Filter(_),
                "cutoff_cv",
                SignalDomain::Control,
            ) => PortId::new(1),
            (NodeDefinition::Filter(_), "res_cv", SignalDomain::Control) => PortId::new(2),
            (
                NodeDefinition::Fooglers(_) | NodeDefinition::LaSynth(_),
                "in",
                SignalDomain::Audio,
            ) => PortId::FIRST,
            (NodeDefinition::KineticModulator(_), "trigger", SignalDomain::Control) => {
                PortId::FIRST
            }
            (NodeDefinition::KineticModulator(_), "duration_cv", SignalDomain::Control) => {
                PortId::new(1)
            }
            (NodeDefinition::ChaoticOsc(_), "reset", SignalDomain::Control) => PortId::FIRST,
            (NodeDefinition::ChaoticOsc(_), "rate_cv", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::MathOscillator(_), "fm", SignalDomain::Control) => PortId::FIRST,
            (NodeDefinition::MathOscillator(_), "param_a", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::MathOscillator(_), "param_b", SignalDomain::Control) => PortId::new(2),
            (
                NodeDefinition::BeatDetector(_) | NodeDefinition::PitchTracker(_),
                "in",
                SignalDomain::Audio,
            ) => PortId::FIRST,
            (NodeDefinition::KeyboardPanner(_), "in", SignalDomain::Audio) => PortId::FIRST,
            (NodeDefinition::FractalOsc(_), "freq_cv", SignalDomain::Control) => PortId::FIRST,
            (
                NodeDefinition::Euclidean(_)
                | NodeDefinition::RandomGates(_)
                | NodeDefinition::TuringMachine(_),
                "clock",
                SignalDomain::Control,
            ) => PortId::FIRST,
            (NodeDefinition::GranularOsc(_), "pitch_cv", SignalDomain::Control) => PortId::FIRST,
            (NodeDefinition::GranularOsc(_), "pos_cv", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::GranularOsc(_), "density_cv", SignalDomain::Control) => PortId::new(2),
            (NodeDefinition::VocalTract(_), "tongue_cv", SignalDomain::Control) => PortId::new(0),
            (NodeDefinition::VocalTract(_), "lips_cv", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::VocalTract(_), "nasality_cv", SignalDomain::Control) => PortId::new(2),
            (NodeDefinition::SpatialPanner(_), "in", SignalDomain::Audio) => PortId::new(0),
            (NodeDefinition::SpatialPanner(_), "x_cv", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::SpatialPanner(_), "y_cv", SignalDomain::Control) => PortId::new(2),
            (NodeDefinition::SpatialPanner(_), "z_cv", SignalDomain::Control) => PortId::new(3),
            (NodeDefinition::SpatialPanner(_), "distance_cv", SignalDomain::Control) => {
                PortId::new(4)
            }
            (NodeDefinition::Fof(_), "pitch_cv", SignalDomain::Control) => PortId::new(0),
            (NodeDefinition::Fof(_), "vowel_cv", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::Fof(_), "breath_cv", SignalDomain::Control) => PortId::new(2),
            (NodeDefinition::VoiceSynth(_), "pitch_cv", SignalDomain::Control) => PortId::new(0),
            (NodeDefinition::VoiceSynth(_), "vowel_cv", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::VoiceSynth(_), "breath_cv", SignalDomain::Control) => PortId::new(2),
            (NodeDefinition::SidOscillator(_), "fm", SignalDomain::Control) => PortId::new(0),
            (NodeDefinition::SidOscillator(_), "pwm", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::SidOscillator(_), "sync", SignalDomain::Audio) => PortId::new(2),
            (NodeDefinition::SidOscillator(_), "ring", SignalDomain::Audio) => PortId::new(3),
            (NodeDefinition::SidOscillator(_), "test", SignalDomain::Control) => PortId::new(4),
            (NodeDefinition::Oscillator(_), "fm", SignalDomain::Control) => PortId::new(0),
            (NodeDefinition::Oscillator(_), "pm", SignalDomain::Control) => PortId::new(1),
            (NodeDefinition::Oscillator(_), "pwm", SignalDomain::Control) => PortId::new(2),
            (NodeDefinition::Oscillator(_), "cross_mod", SignalDomain::Control) => PortId::new(3),
            (NodeDefinition::Oscillator(_), "sync", SignalDomain::Audio) => PortId::new(4),
            (NodeDefinition::DriftGenerator(_), "rate_cv", SignalDomain::Control) => PortId::new(0),
            _ => {
                oscillator_audio_modulation_port(&target.definition, edge.to.port.as_str(), domain)
                    .ok_or_else(|| unsupported(edge.id, "target port/domain"))?
            }
        };
        builder = builder.connect(
            (core(edge.from.node)?, outlet),
            (core(edge.to.node)?, port),
            domain,
        );
    }
    for route in &routes {
        builder = builder.modulate(
            (
                core(
                    route
                        .signal_source_node()
                        .ok_or_else(|| unsupported(route.matrix, "modulation source kind"))?,
                )?,
                PortId::FIRST,
            ),
            (core(route.target)?, route.parameter),
            route.depth,
        );
    }
    let endpoint = graph
        .output
        .as_ref()
        .ok_or_else(|| unsupported(graph.id, "output"))?;
    if matches!(
        graph
            .nodes
            .iter()
            .find(|node| node.id == endpoint.node)
            .map(|node| &node.definition),
        Some(NodeDefinition::Envelope(_))
    ) {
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
    let mut derived = NativeBindings::prepare(binding_quote.derived, "derived node bindings")?;
    let patch_owner = checked(LogicalPatchIdentity::new(ns, instance.patch.id.as_u64()))?;
    let instance_owner = checked(LogicalInstrumentIdentity::new(ns, instance.id.as_u64()))?;
    let track_owner = checked(LogicalTrackIdentity::new(ns, binding.track.id.as_u64()))?;
    let channel_owner = checked(LogicalChannelIdentity::new(
        ns,
        instance.channel.id.as_u64(),
    ))?;
    let master_owner = checked(LogicalBusIdentity::new(ns, data.master.id.as_u64()))?;
    for stage in performance_stages(policy) {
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
            PerformanceStage::TrackMix => (
                if binding.shared_tracks {
                    DerivedNodeRole::SharedInstanceTrackMix {
                        owner: instance_owner,
                    }
                } else {
                    DerivedNodeRole::TrackPerformanceMix { owner: track_owner }
                },
                IrNodeKind::Balance {
                    level: amplitude(binding.track.mix.volume.as_normalized().as_f32())?,
                    pan: pan(binding.track.mix.pan.as_f32())?,
                    muted: binding.track.mix.mute,
                },
                ExecutionScope::Voice,
            ),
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
                IrNodeKind::Trim { level: master_gain },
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
    let voices = VoiceCount::measured(instance.performance.max_voices.as_u32());
    let ir = ir_storage::checked_ir(
        builder
            .tuning(ExecutionScope::Voice, prepared_tuning)
            .declaring(ownership.declarations(voices, StealingPolicy::None)?)
            .build(),
    )?;
    let plan = compile_core(&ir, &RenderConfig::new(host)).into_plan()?;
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
    let target = plan
        .resolve_note(gate_address)
        .ok_or_else(|| unsupported(gate, "compiled note address"))?;
    let mut dispositions =
        source_storage::reserve(graph_quote.disposition_entries(), "graph dispositions")?;
    source_storage::push(
        &mut dispositions,
        Disposition::UnqualifiedWholePerformance,
        "graph dispositions",
    )?;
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
    Ok(GraphProduct {
        plan,
        target,
        authored,
        derived,
        lowered_nodes,
        lowered_edges,
        modulations,
        dispositions,
    })
}
