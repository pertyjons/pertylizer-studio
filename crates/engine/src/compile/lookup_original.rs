//! Frozen parent896a10d7 lower/output/binder algorithms, with original HashMaps.
//! Name/visibility and borrowed argument-wrapper adapters only; no new index is called.
use super::lowering_schedule_original::Lowering;
use super::*;
pub(super) fn lower_original(
    ir: &GraphIr,
    profile: &HostProfile,
    validated: &Validated,
    warnings: &mut Vec<CompileWarning>,
    policy: ArenaPolicy,
    paths: &crate::latency::PathLatencies,
    preparation: PlanPreparation<'_>,
) -> Result<Lowered, storage::PreparationStorageError> {
    let PlanPreparation {
        id: plan_id,
        sampler_maps: mut prepared_sampler_maps,
        sampler_preparation,
    } = preparation;
    let rate = profile.capabilities().sample_rate();
    let mut state = Lowering {
        ops: Vec::new(),
        prepared_nodes: Vec::new(),
        node_timings: Vec::new(),
        widths: Vec::new(),
        inserted: 0,
        states: 0,
    };
    let mut fault = None;
    let mut compensation_history = 0_u64;
    let compensation: HashMap<_, _> = paths
        .edges()
        .iter()
        .filter(|edge| edge.compensation() != FrameCount::ZERO)
        .map(|edge| (edge.edge(), edge.compensation()))
        .collect();
    let mut parameter_targets = Vec::new();
    let mut parameter_addresses = Vec::new();
    let mut taps: Vec<crate::plan::TapTarget> = Vec::new();
    let mut tap_addresses = Vec::new();
    let mut note_targets = Vec::new();
    let mut note_addresses = Vec::new();

    // Indexed once, because the naive form is quadratic: a plan near `max_nodes` would
    // otherwise scan every edge for every node. Hashing off the audio thread is fine;
    // a compile that takes a billion steps for an admitted plan is not. Keyed by
    // **port**, not by node: a node with two inputs has two of them, and validation has
    // already refused a second edge into either.
    let mut source_of: HashMap<(NodeId, PortId), NodeId> = HashMap::with_capacity(ir.edges().len());
    for edge in ir.edges() {
        source_of.entry(edge.to()).or_insert(edge.from().0);
    }
    // Every cable into each input port, in ascending source identity — the order a summed
    // port adds them in, which is a function of identity and not of declaration position
    // (`SOUND-INV-008`), and the order the one cable of an ordinary port is found in
    // (validation refused a second). Keyed by port, as `source_of` is.
    let mut edges_into: HashMap<(NodeId, PortId), Vec<(crate::ir::EdgeId, NodeId)>> =
        HashMap::with_capacity(ir.edges().len());
    for edge in ir.edges() {
        edges_into
            .entry(edge.to())
            .or_default()
            .push((edge.id(), edge.from().0));
    }
    for arrivals in edges_into.values_mut() {
        arrivals.sort_by_key(|(edge, from)| (*from, *edge));
    }
    // The validator's record of which edges need the widening, which is the one authority
    // on it; lowering does not re-derive it from the layouts.
    let converted: HashMap<crate::ir::EdgeId, crate::validate::Conversion> = validated
        .conversions()
        .iter()
        .map(|conversion| (conversion.edge, conversion.conversion))
        .collect();
    let mut channels: Vec<crate::plan::ChannelRecord> = Vec::new();
    // `SOUND-INV-034`: the bus strips and the sends, with their slots, resolved into
    // records once every identity is minted below.
    let mut bus_strips: Vec<(NodeId, crate::ir::BusTag, [ParameterSlot; 3])> = Vec::new();
    let mut send_nodes: Vec<(
        NodeId,
        crate::ir::ExecutionScope,
        bool,
        ParameterSlot,
        ParameterSlot,
    )> = Vec::new();
    let mut slots: HashMap<NodeId, BufferSlot> = HashMap::with_capacity(ir.nodes().len());
    // The node's place in the *state* tables, which is what a note target addresses. Kept
    // beside the buffer slots rather than derived from them: they are two numberings, and
    // the output node has one of them and not the other.
    let mut node_slots: HashMap<NodeId, NodeSlot> = HashMap::with_capacity(ir.nodes().len());
    // Prepared records are shared across voice instances; state indices cannot address them.
    let mut prepared_slots: HashMap<NodeId, crate::plan::PreparedSlot> =
        HashMap::with_capacity(ir.nodes().len());

    let kinds: HashMap<NodeId, IrNodeKind> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.kind()))
        .collect();

    // `P06-S001`: the voice scope is instantiated once per identity index of the plan's
    // note producers, over one prepared record per node. Every other scope renders once.
    let voices = usize::try_from(ir.voice_instances().get()).unwrap_or(usize::MAX);
    let scopes: HashMap<NodeId, crate::ir::ExecutionScope> = ir
        .nodes()
        .iter()
        .map(|node| (node.id(), node.scope()))
        .collect();
    // A voice-scope node's outputs, one per instance, in instance order.
    let mut voice_slots: HashMap<NodeId, Vec<BufferSlot>> = HashMap::new();
    // The voice-scope nodes whose output the scope's outside reads, summed below.
    let summed = voice_sum_sources(ir);
    // ADR-0058: a stealing plan sums even a single voice, so the taken voice has a sum step
    // to be faded on; and it records where each instance's steps begin.
    let steals = ir.declarations().stealing.steals();
    let mut instance_groups: Vec<NodeSlot> = Vec::new();
    let mut sum_groups: Vec<NodeSlot> = Vec::new();

    // ADR-0026 clause 3: the plan's sample table, one entry per **distinct** sample the IR
    // holds, compared by content as the tunings are and for the same reason — a digest is
    // a hash and a collision would have two zones read one buffer. Every IR reference
    // resolves to a slot here, and that resolution is what the prepare context carries.
    // Only the samples a sampler node reaches through its map are prepared into the plan:
    // `GraphIr::sample_bytes` charges exactly that set, and a sample the IR holds but no
    // sampler plays must not be allocated unpaid for. An independent read found every IR
    // sample prepared. An unreached reference resolves to no slot.
    let mut reached = vec![false; ir.samples().len()];
    for node in ir.nodes() {
        if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } = node.kind()
            && let Some(map) = ir.map_of(map)
        {
            for zone in map.zones() {
                if let Some(flag) = reached.get_mut(zone.sample().index()) {
                    *flag = true;
                }
            }
        }
    }
    let mut prepared_samples: Vec<crate::sample::PreparedSample> = Vec::new();
    let sample_slots: Vec<Option<crate::plan::SampleSlot>> = ir
        .samples()
        .iter()
        .zip(reached)
        .map(|(sample, reached)| {
            if !reached {
                return None;
            }
            let index = prepared_samples
                .iter()
                .position(|held| held == sample)
                .unwrap_or_else(|| {
                    prepared_samples.push(sample.clone());
                    prepared_samples.len() - 1
                });
            Some(crate::plan::SampleSlot::new(plan_id, index))
        })
        .collect();

    // `SOUND-INV-027`: the modulation sources are lowered first, in the validated order
    // among themselves, so their steps form the pre-pass the renderer runs ahead of the
    // quantum's positioned writes. A source depends on no cable (validation refused one
    // with an input) and on no node but an earlier source (a modulation into it), so
    // pulling it forward keeps every dependency the order established. A plan with no
    // modulation lowers in exactly the validated order, and its schedule is unchanged.
    let mut order: Vec<NodeId> = validated
        .order()
        .iter()
        .copied()
        .filter(|id| ir.is_modulation_source(*id))
        .collect();
    let sources = order.len();
    order.extend(
        validated
            .order()
            .iter()
            .copied()
            .filter(|id| !ir.is_modulation_source(*id)),
    );
    // The modulation steps for targets outside the pre-pass, gathered as their rows are
    // built and spliced in after the last source's step; the steps for targets inside it
    // are inserted ahead of the target's own step as it is lowered.
    let mut deferred_modulations: Vec<PlanOp> = Vec::new();
    let mut prepass_end: Option<usize> = None;

    for (position, id) in order.iter().enumerate() {
        if position == sources {
            prepass_end = Some(state.ops.len());
        }
        let Some(kind) = kinds.get(id).copied() else {
            continue;
        };
        let Some(descriptor) = ir.descriptor(kind) else {
            OriginalOutput {
                slots: &slots,
                source_of: &source_of,
            }
            .run(ir, profile, validated, warnings, &mut state, *id)?;
            continue;
        };
        let in_voice = scopes.get(id) == Some(&crate::ir::ExecutionScope::Voice);
        let instances = if in_voice { voices } else { 1 };

        let mut context = node::PrepareContext {
            base_rate: rate,
            rate,
            ir,
            samples: &sample_slots,
            plan: plan_id,
            tuning: scopes.get(id).and_then(|scope| ir.tuning_of(*scope)),
            sampler_maps: &mut prepared_sampler_maps,
            sampler_preparation,
        };
        let prepared = match node::prepare(*id, kind, &mut context) {
            Ok(prepared) => prepared,
            Err(error) => {
                // The schedule is still built, with silence where the node would have
                // been, so the arena and the report describe a plan of the right shape.
                // Nothing renders it: the outcome carries the refusal.
                fault = fault.or(Some(error));
                PreparedNode::Silence
            }
        };
        // One prepared record, whatever the instance count: shared, never cloned.
        let prepared_slot = state.prepare(prepared);
        prepared_slots.insert(*id, prepared_slot);
        // The declaration's timing at this rate, kept per node for the diagnostics reader
        // (`SOUND-INV-033`); the walk is in ascending identity, so the table is too.
        state.node_timings.push((*id, node::timing_of(kind, rate)));
        // ADR-0041 clause 5: the channel count is a property of the port, so the width of
        // the region the node writes comes from the port table rather than from the
        // stream. Every authored kind declares a mono output today; asking the port is
        // what makes that a fact about the node rather than an assumption here.
        let out_layout = descriptor
            .ports
            .iter()
            .find(|port| port.direction() == crate::validate::PortDirection::Output)
            .map_or(ChannelLayout::Mono, |port| port.layout());

        // Resolve every source/widening first, then schedule each compensation cable's
        // instances contiguously. These groups own reset state just like authored voice
        // nodes; compensation after a voice sum is shared and receives no steal reset.
        let mut aligned: HashMap<crate::ir::EdgeId, Vec<BufferSlot>> = HashMap::new();
        for port in descriptor
            .ports
            .iter()
            .filter(|port| port.direction() == crate::validate::PortDirection::Input)
        {
            for (edge, from) in edges_into
                .get(&(*id, port.id()))
                .map_or(&[][..], Vec::as_slice)
            {
                let Some(frames) = compensation.get(edge) else {
                    continue;
                };
                let mut sources = Vec::with_capacity(instances);
                for instance in 0..instances {
                    let source = match voice_slots.get(from) {
                        Some(per_instance) if in_voice => per_instance.get(instance).copied(),
                        _ => slots.get(from).copied(),
                    };
                    if let Some(source) = source {
                        sources.push((
                            instance,
                            match converted.get(edge) {
                                Some(conversion) => state.widen(
                                    source,
                                    port.layout(),
                                    *edge,
                                    *conversion,
                                    instance_role(in_voice, instance),
                                    warnings,
                                )?,
                                None => source,
                            },
                        ));
                    }
                }
                let len = match frames.as_usize() {
                    Some(len) => len,
                    None => {
                        fault = fault.or(Some(CompileError::LatencyUnrepresentable {
                            node: *id,
                            frames: *frames,
                        }));
                        0
                    }
                };
                let mut buffers = Vec::with_capacity(instances);
                for (instance, source) in sources {
                    let prepared = state.prepare(PreparedNode::Latency { frames: len });
                    let (slot, buffer) = state.schedule(
                        &node::latency_descriptor(),
                        prepared,
                        crate::node::kernels::pair_inputs(Some(source), None),
                        port.layout(),
                        instance_role(in_voice, instance),
                    )?;
                    if in_voice && buffers.is_empty() {
                        instance_groups.push(slot);
                    }
                    buffers.push(buffer);
                    state.inserted += 1;
                    compensation_history = compensation_history.saturating_add(
                        frames
                            .as_u64()
                            .saturating_mul(port.layout().channels() as u64)
                            .saturating_mul(size_of::<f32>() as u64),
                    );
                }
                aligned.insert(*edge, buffers);
            }
        }

        // Every instance's inputs are resolved — and any widening scheduled — **before** the
        // first instance step, and every accumulate after the last, so the instance steps
        // occupy contiguous state slots: a parameter target and an instance group address
        // instance `k` as `first + k`, and an inserted step between two instances would be
        // what instance `k` addressed. An independent read built exactly that.
        let mut bound: Vec<([Option<BufferSlot>; MAX_INPUTS], Vec<BufferSlot>)> =
            Vec::with_capacity(instances);
        for instance in 0..instances {
            // Inputs in the order the node declares them, so port identity — not edge
            // order, and not declaration order — decides which slot a kernel reads first.
            // A source in the voice scope is read from the **same instance**; a source
            // outside it is the one shared buffer every instance reads.
            let mut inputs = [None; MAX_INPUTS];
            // The cables a summed port adds after its first, each already the port's layout
            // (`SOUND-INV-031`); accumulated into the node's own output once its step exists.
            let mut summed: Vec<BufferSlot> = Vec::new();
            let declared = descriptor
                .ports
                .iter()
                .filter(|port| port.direction() == crate::validate::PortDirection::Input);
            for (index, port) in declared.enumerate() {
                let arrivals = if matches!(kind, IrNodeKind::FeedbackDelay) {
                    &[][..]
                } else {
                    edges_into
                        .get(&(*id, port.id()))
                        .map_or(&[][..], Vec::as_slice)
                };
                let mut resolved: Vec<BufferSlot> = Vec::with_capacity(arrivals.len());
                for (edge, from) in arrivals {
                    if let Some(buffer) = aligned
                        .get(edge)
                        .and_then(|buffers| buffers.get(instance))
                        .copied()
                    {
                        resolved.push(buffer);
                        continue;
                    }
                    let buffer = match voice_slots.get(from) {
                        // Only a consumer inside the scope reads a voice-scope source
                        // per instance; one outside it reads what the scope's outside
                        // reads — the voice sum, which is what `slots` holds for it.
                        Some(per_instance) if in_voice => per_instance.get(instance).copied(),
                        _ => slots.get(from).copied(),
                    };
                    let Some(buffer) = buffer else {
                        continue;
                    };
                    // `SOUND-INV-014`: a narrower signal reaching a declared wider input is
                    // widened by a scheduled conversion, exactly as one reaching the output
                    // is, on the validator's record of the edge.
                    let buffer = match converted.get(edge) {
                        Some(conversion) => state.widen(
                            buffer,
                            port.layout(),
                            *edge,
                            *conversion,
                            instance_role(in_voice, instance),
                            warnings,
                        )?,
                        None => buffer,
                    };
                    resolved.push(buffer);
                    if port.fan_in() == crate::validate::FanIn::One {
                        break;
                    }
                }
                let mut resolved = resolved.into_iter();
                let source = resolved.next();
                summed.extend(resolved);
                if let Some(entry) = inputs.get_mut(index) {
                    *entry = source;
                }
            }
            bound.push((inputs, summed));
        }
        let mut first_node = None;
        let mut outs = Vec::with_capacity(instances);
        let mut sums: Vec<(BufferSlot, Vec<BufferSlot>)> = Vec::with_capacity(instances);
        for (instance, (inputs, summed)) in bound.into_iter().enumerate() {
            let (node_slot, out) = state.schedule(
                &descriptor,
                prepared_slot,
                inputs,
                out_layout,
                instance_role(in_voice, instance),
            )?;
            let first = *first_node.get_or_insert(node_slot);
            // The contiguity the addressing relies on, held rather than assumed: a step
            // scheduled between two instances is a compiler defect, refused here.
            if node_slot.index() != first.index().saturating_add(outs.len()) {
                fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id }));
            }
            outs.push(out);
            sums.push((out, summed));
        }
        // `SOUND-INV-031`: each instance's own step seeded its output with the first cable;
        // every further cable is accumulated into that region, in identity order, by the
        // voice sum's own step. Linear, in float, unclamped.
        for (instance, (out, summed)) in sums.into_iter().enumerate() {
            for source in summed {
                let accumulate = node::accumulate_descriptor();
                let accumulate_prepared = state.prepare(node::prepare_copy());
                let _ = state.schedule_into(
                    &accumulate,
                    accumulate_prepared,
                    crate::node::kernels::pair_inputs(Some(source), Some(out)),
                    out_layout,
                    out,
                    instance_role(in_voice, instance),
                )?;
                state.inserted += 1;
            }
        }
        let Some(node_slot) = first_node else {
            continue;
        };
        node_slots.insert(*id, node_slot);
        if in_voice {
            voice_slots.insert(*id, outs.clone());
            instance_groups.push(node_slot);
        }
        // What the scope's outside reads: the one output where there is one instance, and
        // the **voice sum** where there are several — instance 0 copied into a sum region,
        // every later instance accumulated into it. The sum is inserted work, and is only
        // inserted where something outside the scope reads the node.
        let outside_reads = if in_voice {
            if (instances > 1 || steals) && summed.binary_search(id).is_ok() {
                let mut sum = None;
                for (instance, out) in outs.iter().copied().enumerate() {
                    match sum {
                        None => {
                            let copy = node::copy_descriptor();
                            let copy_prepared = state.prepare(node::prepare_copy());
                            let (first_sum, region) = state.schedule(
                                &copy,
                                copy_prepared,
                                crate::node::kernels::pair_inputs(Some(out), None),
                                out_layout,
                                NodeRole::SharedSum,
                            )?;
                            state.inserted += 1;
                            instance_groups.push(first_sum);
                            sum_groups.push(first_sum);
                            sum = Some(region);
                        }
                        Some(region) => {
                            let accumulate = node::accumulate_descriptor();
                            let accumulate_prepared = state.prepare(node::prepare_copy());
                            let _ = state.schedule_into(
                                &accumulate,
                                accumulate_prepared,
                                crate::node::kernels::pair_inputs(Some(out), Some(region)),
                                out_layout,
                                region,
                                NodeRole::SharedSum,
                            )?;
                            state.inserted += 1;
                            let _ = instance;
                        }
                    }
                }
                sum
            } else {
                outs.first().copied()
            }
        } else {
            outs.first().copied()
        };
        if let Some(out) = outside_reads {
            slots.insert(*id, out);
        }

        // One addressable slot per control, and one **row per instance** of the node behind
        // it, grouped: a write to the slot fans out over the group, and a note's magnitude
        // lands on the row of its own instance (`P06-S001`). A not-modulatable control
        // compiles to no slot at all (`SOUND-INV-023`).
        //
        // `SOUND-INV-027`: the modulation steps into each row, one per edge landing on the
        // control, the last of them marked so the row composes once. A source in the voice
        // scope is read from the row's own instance; one outside it is read from the buffer
        // every instance shares. A step for a control of a modulation source is inserted
        // ahead of the source's own steps in the pre-pass; a step for any other control is
        // deferred and spliced in after the last source.
        let is_source = ir.is_modulation_source(*id);
        let mut own_modulations: Vec<PlanOp> = Vec::new();
        for spec in &descriptor.controls {
            if !spec.law.admits_writes() {
                continue;
            }
            let slot = ParameterSlot::new(plan_id, parameter_targets.len());
            let landing: Vec<&crate::ir::IrModulation> = ir
                .modulations()
                .iter()
                .filter(|modulation| modulation.target() == (*id, spec.parameter))
                .collect();
            for instance in 0..instances {
                let row = parameter_targets.len().saturating_add(instance);
                for (position, modulation) in landing.iter().enumerate() {
                    let is_last = position + 1 == landing.len();
                    let step = match modulation.source_kind() {
                        crate::ir::IrModulationSource::Signal {
                            node: source,
                            port: outlet,
                            timing: crate::ir::ModulationTiming::CurrentQuantum,
                        } => {
                            let buffer = match voice_slots.get(&source) {
                                Some(per_instance) => per_instance.get(instance).copied(),
                                None => slots.get(&source).copied(),
                            }
                            .and_then(|base| ir.routed_output(source, outlet, base));
                            let Some(buffer) = buffer else {
                                continue;
                            };
                            PlanOp::Modulate(crate::plan::ModulationStep::new(
                                buffer,
                                row,
                                modulation.depth().amount(),
                                is_last,
                            ))
                        }
                        crate::ir::IrModulationSource::Signal {
                            node: source,
                            timing: crate::ir::ModulationTiming::PreviousQuantum,
                            ..
                        } => {
                            let Some(base_slot) = delayed_base_slot(ir, modulation.id()) else {
                                fault = fault.or(Some(CompileError::DestinationWithoutSlot {
                                    node: source,
                                }));
                                continue;
                            };
                            let src_instance = if ir
                                .scope_of(source)
                                .is_some_and(crate::ir::ExecutionScope::is_voice)
                            {
                                instance
                            } else {
                                0
                            };
                            PlanOp::Modulate(crate::plan::ModulationStep::new_delayed(
                                crate::plan::DelayedModulationSlot::new(
                                    base_slot.saturating_add(src_instance),
                                ),
                                row,
                                modulation.depth().amount(),
                                is_last,
                            ))
                        }
                        crate::ir::IrModulationSource::Parameter {
                            node: src_node,
                            parameter: src_param,
                            read,
                        } => {
                            let Some(src_base) =
                                parameter_row_base(ir, &order, src_node, src_param)
                            else {
                                fault = fault.or(Some(CompileError::DestinationWithoutSlot {
                                    node: src_node,
                                }));
                                continue;
                            };
                            let src_instance = if ir
                                .scope_of(src_node)
                                .is_some_and(crate::ir::ExecutionScope::is_voice)
                            {
                                instance
                            } else {
                                0
                            };
                            PlanOp::Modulate(crate::plan::ModulationStep::new_parameter(
                                crate::plan::ParameterRow::new(
                                    plan_id,
                                    src_base.saturating_add(src_instance),
                                ),
                                read,
                                row,
                                modulation.depth().amount(),
                                is_last,
                            ))
                        }
                    };
                    if is_source {
                        own_modulations.push(step);
                    } else {
                        deferred_modulations.push(step);
                    }
                }
            }
            for instance in 0..instances {
                parameter_targets.push(ParameterTarget {
                    unison: None,
                    voice_group: None,
                    processing_rate: crate::oversampling::InstrumentRate::Base,
                    sampler_cut: if spec.control == crate::node::kernels::SAMPLER_TRIGGER
                        && ir.sampler_in_direct_note_island(*id)
                    {
                        crate::plan::SamplerTransportCut::DirectIsland
                    } else {
                        crate::plan::SamplerTransportCut::Legacy
                    },
                    sampler_map: match prepared {
                        crate::node::kernels::PreparedNode::Sampler { map, .. }
                        | crate::node::kernels::PreparedNode::NoteSampler { map, .. }
                            if spec.control == crate::node::kernels::SAMPLER_TRIGGER =>
                        {
                            Some(map)
                        }
                        _ => None,
                    },
                    write_policy: if spec.control == crate::node::kernels::SAMPLER_TRIGGER
                        && ir.sampler_requires_context(*id)
                    {
                        crate::plan::ParameterWritePolicy::NoteContext
                    } else {
                        crate::plan::ParameterWritePolicy::Scalar
                    },
                    controller: spec.controller,
                    node: NodeSlot::new(node_slot.index().saturating_add(instance)),
                    control: spec.control,
                    law: spec.law,
                    unit: spec.default.unit(),
                    smoothing: spec.smoothing,
                    instances: crate::quantities::VoiceCount::measured(
                        u32::try_from(instances).unwrap_or(u32::MAX),
                    ),
                    // The value the node was prepared with; the declaration's resting value
                    // where the prepared record carries none — a gate released, a velocity full.
                    base: crate::node::kernels::authored_value(&prepared, spec.control)
                        .unwrap_or(spec.default.as_parameter_value()),
                    rate: spec.rate,
                });
            }
            parameter_addresses.push(ParameterAddress {
                node: *id,
                parameter: spec.parameter,
                slot,
            });
        }
        // `SOUND-INV-031`: a channel record with the slots its three controls compile to;
        // its identity is minted below, once every channel is known. `SOUND-INV-034`: the
        // same strip in a bus scope is the bus's, and a send keeps its level's slot.
        let slot_of = |parameter: crate::ir::ParameterId| {
            parameter_addresses
                .iter()
                .rev()
                .find(|address| address.node == *id && address.parameter == parameter)
                .map(|address| address.slot)
        };
        if matches!(kind, IrNodeKind::Channel { .. }) {
            match (
                slot_of(crate::ir::parameters::CHANNEL_FADER),
                slot_of(crate::ir::parameters::CHANNEL_PAN),
                slot_of(crate::ir::parameters::CHANNEL_MUTE),
                scopes.get(id).copied(),
            ) {
                (Some(fader), Some(pan), Some(mute), Some(crate::ir::ExecutionScope::Bus(tag))) => {
                    bus_strips.push((*id, tag, [fader, pan, mute]));
                }
                (
                    Some(fader),
                    Some(pan),
                    Some(mute),
                    Some(crate::ir::ExecutionScope::Channel(tag)),
                ) => {
                    channels.push(crate::plan::ChannelRecord {
                        id: crate::plan::ChannelId::new(plan_id, channels.len()),
                        tag,
                        node: *id,
                        fader,
                        pan,
                        mute,
                    });
                }
                _ => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id })),
            }
        }
        let send_slots = match kind {
            IrNodeKind::Send { .. } => Some((
                slot_of(crate::ir::parameters::SEND_LEVEL),
                slot_of(crate::ir::parameters::SEND_MUTE),
                false,
            )),
            IrNodeKind::PostFaderSend { .. } => Some((
                slot_of(crate::ir::parameters::POST_FADER_SEND_LEVEL),
                slot_of(crate::ir::parameters::POST_FADER_SEND_MUTE),
                true,
            )),
            _ => None,
        };
        if let Some((level, mute, post_fader)) = send_slots {
            match (level, mute, scopes.get(id).copied()) {
                (Some(level), Some(mute), Some(scope)) => {
                    send_nodes.push((*id, scope, post_fader, level, mute));
                }
                _ => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id })),
            }
        }
        if !own_modulations.is_empty() {
            // Ahead of this source's steps: the composition its kernel then reads. The steps
            // are the last `instances` operations scheduled, since a source has no sum.
            let at = state.ops.len().saturating_sub(instances);
            for (offset, step) in own_modulations.into_iter().enumerate() {
                state.ops.insert(at.saturating_add(offset), step);
            }
        }

        // `SOUND-INV-022`: the kind's declared taps, one row per instance, each naming that
        // instance's step and its output region — present in the plan whether or not anything
        // will subscribe. The address names instance 0's row; a per-instance tap is later
        // work. The region is the lowering's virtual slot here; the arena's mapping resolves
        // it below.
        for tap in crate::node::declaration(kind).map_or(&[][..], |declared| declared.taps) {
            let slot = crate::plan::TapSlot::new(plan_id, taps.len());
            for (instance, out) in outs.iter().enumerate() {
                taps.push(crate::plan::TapTarget {
                    node: NodeSlot::new(node_slot.index().saturating_add(instance)),
                    region: *out,
                    data: tap.data,
                    rate: crate::oversampling::InstrumentRate::Base,
                    bytes_per_quantum: crate::quantities::QuantumBytes::measured(
                        (out_layout.channels() as u64)
                            .saturating_mul(u64::from(crate::time::QUANTUM_FRAMES))
                            .saturating_mul(size_of::<f32>() as u64),
                    ),
                });
            }
            tap_addresses.push(crate::plan::TapAddress {
                node: *id,
                port: tap.port,
                slot,
                instances: crate::quantities::VoiceCount::measured(
                    u32::try_from(outs.len()).unwrap_or(u32::MAX),
                ),
            });
        }

        // A playable node gets one note slot. The control it names is the kind's, so a
        // caller plays the node and never learns which control being played moves — which
        // is what lets Phase 6's voice pool address a voice without knowing its graph.
        if let Some(control) = descriptor.note_control {
            // The gate's own parameter slot, which its edges are composed through: the first
            // row of the control's group, the renderer adding the instance. Absent only if
            // the gate declared itself not-modulatable, which the declaration tests forbid
            // for a note control; refused rather than played around.
            let Some(parameter) = parameter_addresses
                .iter()
                .rev()
                .find(|address| address.node == *id)
                .and_then(|_| {
                    parameter_targets
                        .iter()
                        .position(|target| target.node == node_slot && target.control == control)
                })
                .map(|index| ParameterSlot::new(plan_id, index))
            else {
                fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id }));
                continue;
            };
            let slot = NoteSlot::new(plan_id, note_targets.len());
            note_targets.push(NoteTarget {
                articulation: ir
                    .scope_of(*id)
                    .map(|scope| ir.scope_allocation(scope))
                    .unwrap_or_default()
                    .articulation(),
                delivery: if descriptor.controls.iter().any(|spec| {
                    spec.control == control
                        && spec.magnitude == Some(crate::node::NoteMagnitude::Trigger)
                }) {
                    crate::plan::NoteGateDelivery::TriggerMagnitude
                } else {
                    crate::plan::NoteGateDelivery::ScalarGate
                },
                // Constructor migration only; frozen controls have no named policies.
                scope_instrument: match ir.scope_of(*id) {
                    Some(crate::ir::ExecutionScope::InstrumentVoice(instrument)) => {
                        Some(instrument)
                    }
                    _ => None,
                },
                node: node_slot,
                control,
                parameter,
                // Filled by `bind_note_magnitudes` below, which needs every node scheduled
                // before it can collect a scope's destinations: a played node may be
                // lowered before the oscillator its key reaches.
                magnitudes: crate::plan::NoteMagnitudeRange::EMPTY,
            });
            note_addresses.push(NoteAddress { node: *id, slot });
        }
    }

    // `SOUND-INV-021`'s binding, and it runs here rather than inside the walk because a
    // scope's destinations are only complete once every node of that scope is scheduled.
    let mut note_magnitudes = Vec::new();
    let mut prepared_tunings = Vec::new();
    if let Err(error) = (OriginalBinder {
        node_slots: &node_slots,
        prepared_slots: &prepared_slots,
        parameter_targets: &parameter_targets,
    })
    .run(
        ir,
        plan_id,
        &note_addresses,
        &mut note_targets,
        &mut note_magnitudes,
        &mut prepared_tunings,
    ) {
        fault = fault.or(Some(error));
    }

    // `SOUND-INV-027`: the pre-pass is the sources' steps, their own compositions, and then
    // every composition into a target outside it — all before the first main-walk step.
    let prepass_end = prepass_end.unwrap_or(state.ops.len());
    let prepass = prepass_end.saturating_add(deferred_modulations.len());
    for (offset, step) in deferred_modulations.into_iter().enumerate() {
        state.ops.insert(prepass_end.saturating_add(offset), step);
    }

    // `SOUND-INV-031`: a channel's identity is its position among the plan's channels in
    // ascending node identity — not in schedule order, which is a function of identity too
    // but of the graph's shape besides, so two plans with the same channels in another
    // topology would number them differently.
    channels.sort_by_key(|record| record.node);
    for (index, record) in channels.iter_mut().enumerate() {
        record.id = crate::plan::ChannelId::new(plan_id, index);
    }
    // `SOUND-INV-034`: a bus's identity is its position among the plan's buses in ascending
    // strip identity, for the reason a channel's is; its entry is the one sum of its scope,
    // which validation held to exactly one. A send's record names whose it is by its scope's
    // tag, where it taps by its kind and scope, and the bus it enters by its one cable's
    // target — every one a fact validation checked, resolved here to the minted identities.
    bus_strips.sort_by_key(|(strip, _, _)| *strip);
    let entry_of: HashMap<crate::ir::ExecutionScope, NodeId> = ir
        .nodes()
        .iter()
        .filter(|node| {
            matches!(node.kind(), IrNodeKind::Mix)
                && matches!(node.scope(), crate::ir::ExecutionScope::Bus(_))
        })
        .map(|node| (node.scope(), node.id()))
        .collect();
    let mut buses: Vec<crate::plan::BusRecord> = Vec::with_capacity(bus_strips.len());
    for (index, (strip, tag, [fader, pan, mute])) in bus_strips.iter().copied().enumerate() {
        match entry_of.get(&crate::ir::ExecutionScope::Bus(tag)).copied() {
            Some(entry) => buses.push(crate::plan::BusRecord {
                id: crate::plan::BusId::new(plan_id, index),
                tag,
                entry,
                strip,
                fader,
                pan,
                mute,
            }),
            None => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: strip })),
        }
    }
    let channel_by_tag: HashMap<crate::ir::ChannelTag, crate::plan::ChannelId> = channels
        .iter()
        .map(|record| (record.tag, record.id))
        .collect();
    let bus_by_tag: HashMap<crate::ir::BusTag, crate::plan::BusId> =
        buses.iter().map(|record| (record.tag, record.id)).collect();
    send_nodes.sort_by_key(|(node, _, _, _, _)| *node);
    let mut sends: Vec<crate::plan::SendRecord> = Vec::with_capacity(send_nodes.len());
    for (node, scope, post_fader, level, mute) in send_nodes {
        let from = match scope {
            crate::ir::ExecutionScope::Channel(tag) => channel_by_tag
                .get(&tag)
                .copied()
                .map(crate::plan::SendSource::Channel),
            crate::ir::ExecutionScope::Bus(tag) => bus_by_tag
                .get(&tag)
                .copied()
                .map(crate::plan::SendSource::Bus),
            _ => None,
        };
        let into = ir
            .edges()
            .iter()
            .find(|edge| edge.from().0 == node)
            .and_then(|edge| match ir.scope_of(edge.to().0) {
                Some(crate::ir::ExecutionScope::Bus(tag)) => bus_by_tag.get(&tag).copied(),
                _ => None,
            });
        let tap = if post_fader || matches!(scope, crate::ir::ExecutionScope::Bus(_)) {
            crate::plan::SendTap::PostFader
        } else {
            crate::plan::SendTap::PreFader
        };
        match (from, into) {
            (Some(from), Some(into)) => sends.push(crate::plan::SendRecord {
                node,
                from,
                tap,
                into,
                level,
                mute,
            }),
            _ => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node })),
        }
    }

    // Capture boundaries after every graph read. The arena includes these reads when
    // deciding liveness and in-place reuse; history itself is outside the arena.
    for id in &order {
        if kinds.get(id) != Some(&IrNodeKind::FeedbackDelay) {
            continue;
        }
        let Some((edge, from)) = edges_into
            .get(&(*id, PortId::FIRST))
            .and_then(|arrivals| arrivals.first())
        else {
            continue;
        };
        let (Some(mut source), Some(node)) =
            (slots.get(from).copied(), node_slots.get(id).copied())
        else {
            fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id }));
            continue;
        };
        if let Some(conversion) = converted.get(edge) {
            source = state.widen(
                source,
                ChannelLayout::Stereo,
                *edge,
                *conversion,
                NodeRole::Global,
                warnings,
            )?;
        }
        state.ops.push(PlanOp::FeedbackWrite { node, source });
    }

    let mut delayed_modulation_voices = Vec::new();
    let mut next_delayed_slot = 0_usize;
    for modulation in ir.modulations() {
        let crate::ir::IrModulationSource::Signal {
            node: source,
            port: outlet,
            timing: crate::ir::ModulationTiming::PreviousQuantum,
        } = modulation.source_kind()
        else {
            continue;
        };
        let is_voice = ir
            .scope_of(source)
            .is_some_and(crate::ir::ExecutionScope::is_voice);
        let src_instances = if is_voice { voices } else { 1 };
        for src_inst in 0..src_instances {
            let buffer = match voice_slots.get(&source) {
                Some(per_instance) => per_instance.get(src_inst).copied(),
                None => slots.get(&source).copied(),
            }
            .and_then(|base| ir.routed_output(source, outlet, base));
            let Some(buffer) = buffer else {
                fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: source }));
                continue;
            };
            state.ops.push(PlanOp::CaptureModulation {
                slot: crate::plan::DelayedModulationSlot::new(next_delayed_slot),
                source: buffer,
            });
            delayed_modulation_voices
                .push(is_voice.then(|| crate::plan::VoiceInstanceIndex::measured(src_inst)));
            next_delayed_slot = next_delayed_slot.saturating_add(1);
        }
    }

    // ADR-0005: lowering emits one buffer per value; the arena decides which of them
    // share storage, once, here. The render loop reads slot indices and learns nothing
    // about it.
    // ADR-0005 clause 6: a tapped value is read after the schedule, so its region stays
    // live to the end of the quantum. The taps' virtual slots are what the arena pins.
    let tapped: Vec<usize> = taps.iter().map(|tap| tap.region.index()).collect();
    let assignment = arena::assign(&state.ops, &state.widths, policy, &tapped)?;
    arena::rewrite(&mut state.ops, &assignment.mapping, &assignment.regions);
    // The same mapping the operations were rewritten through, so a tap names the physical
    // region the node's output actually occupies.
    for tap in &mut taps {
        if let Some(physical) = assignment.mapping.get(tap.region.index()).copied() {
            tap.region = physical;
        }
    }

    let mut authored_state_nodes: Vec<_> = node_slots
        .into_iter()
        .filter_map(|(id, slot)| Some((id, *scopes.get(&id)?, slot)))
        .collect();
    authored_state_nodes.sort_by_key(|(id, _, _)| *id);
    let non_voice_state_nodes = authored_state_nodes
        .iter()
        .copied()
        .filter(|(_, scope, _)| *scope != crate::ir::ExecutionScope::Voice)
        .collect();

    Ok(Lowered {
        id: plan_id,
        ops: state.ops,
        regions: assignment.regions,
        inserted: state.inserted,
        compensation_history,
        fault,
        prepared_nodes: state.prepared_nodes,
        node_timings: state.node_timings,
        non_voice_state_nodes,
        authored_state_nodes,
        instance_groups,
        instance_group_owners: Vec::new(),
        sum_groups,
        sum_group_owners: Vec::new(),
        voice_identity_map: Vec::new(),
        parameter_targets,
        parameter_addresses,
        taps,
        tap_addresses,
        channels,
        buses,
        sends,
        note_targets,
        note_addresses,
        note_magnitudes,
        prepared_tunings,
        prepared_samples,
        // A refused lowering may hold fewer maps than its reserved capacity. Nothing
        // can render that table; drop it cold instead of allocating to shrink it.
        prepared_sampler_maps: if fault.is_some() {
            Box::default()
        } else {
            prepared_sampler_maps.into_boxed_slice()
        },
        prepass,
        delayed_modulation_voices,
    })
}

struct OriginalOutput<'a> {
    slots: &'a HashMap<NodeId, BufferSlot>,
    source_of: &'a HashMap<(NodeId, PortId), NodeId>,
}
impl OriginalOutput<'_> {
    fn run(
        &self,
        ir: &GraphIr,
        profile: &HostProfile,
        validated: &Validated,
        warnings: &mut Vec<CompileWarning>,
        state: &mut Lowering,
        id: NodeId,
    ) -> Result<(), storage::PreparationStorageError> {
        let slots = self.slots;
        let source_of = self.source_of;

        let Some(source) = source_of
            .get(&(id, PortId::FIRST))
            .and_then(|from| slots.get(from).copied())
        else {
            return Ok(());
        };
        let layout = profile.capabilities().channel_layout();
        // The **validator's** record decides this, not the layout: validation is the one
        // authority on what an edge needs, and re-deriving it here would make lowering a
        // second one that could disagree.
        let widening = ir
            .edges()
            .iter()
            .find(|edge| edge.to().0 == id)
            .and_then(|edge| {
                validated
                    .conversions()
                    .iter()
                    .find(|conversion| conversion.edge == edge.id())
            })
            .copied();

        // ADR-0041 clauses 2 and 8: a signal of `c` channels occupies **one** region of
        // `c * Q` samples, so a mono signal reaching a wider port is widened by one scheduled
        // operation that duplicates each sample into both channels of one wider region —
        // not, as ADR-0002 clause 2 had it, by one buffer and one operation per channel.
        let out = match widening {
            Some(widening) => {
                let copy = node::copy_descriptor();
                let prepared = state.prepare(node::prepare_copy());
                let (_, out) = state.schedule(
                    &copy,
                    prepared,
                    crate::node::kernels::pair_inputs(Some(source), None),
                    layout,
                    NodeRole::Global,
                )?;
                state.inserted += 1;
                // Clause 9's third requirement. The schedule and the buffer count carry the
                // conversion; without this a reader of the outcome would have to infer from
                // the operation list that the compiler widened their signal.
                warnings.push(CompileWarning::ConversionInserted {
                    edge: widening.edge,
                    conversion: widening.conversion,
                });
                out
            }
            // The signal already has the stream's layout, so the boundary is a copy and the
            // schedule holds no conversion at all.
            None => source,
        };
        state.ops.push(PlanOp::Output { source: out });
        Ok(())
    }
}
struct OriginalBinder<'a> {
    node_slots: &'a HashMap<NodeId, NodeSlot>,
    prepared_slots: &'a HashMap<NodeId, crate::plan::PreparedSlot>,
    parameter_targets: &'a [ParameterTarget],
}
impl OriginalBinder<'_> {
    fn run(
        &self,
        ir: &GraphIr,
        plan_id: crate::plan::PlanId,
        note_addresses: &[NoteAddress],
        note_targets: &mut [NoteTarget],
        note_magnitudes: &mut Vec<NoteMagnitudeTarget>,
        prepared_tunings: &mut Vec<crate::tuning::PreparedTuning>,
    ) -> Result<(), CompileError> {
        let node_slots = self.node_slots;
        let prepared_slots = self.prepared_slots;
        let parameter_targets = self.parameter_targets;

        let scopes: HashMap<NodeId, crate::ir::ExecutionScope> = ir
            .nodes()
            .iter()
            .map(|node| (node.id(), node.scope()))
            .collect();
        // `P08-S002`: a note's destinations are its **island's** — the nodes of its scope it is
        // connected to — so a whole project's instruments, each its own island in the one voice
        // scope, are bound apart.
        let islands = ir.note_islands();
        // The slot of each (node, control), indexed once: a destination is resolved by one
        // lookup rather than a search over the target table per destination, which an
        // independent review found quadratic in the node count for a scope of many pitch
        // destinations — and lowering runs before the exact budget refusal.
        let slot_of: HashMap<(NodeSlot, crate::node::kernels::ControlIndex), ParameterSlot> =
            parameter_targets
                .iter()
                .enumerate()
                .map(|(index, target)| {
                    (
                        (target.node, target.control),
                        ParameterSlot::new(plan_id, index),
                    )
                })
                .collect();

        // Two playable nodes in one island share one set of destinations, so playing either
        // would move the other's velocity. Checked over the note addresses, which is exactly
        // the set of playable nodes. The invariant states the rule over the voice scope — that
        // is where two instruments land — and the check is over every scope's islands because
        // the reason is: the binding merges within an island, whichever scope it is in.
        let mut played: Vec<(crate::ir::NoteIsland, NodeId)> = Vec::new();
        for address in note_addresses {
            let (Some(scope), Some(island)) = (
                scopes.get(&address.node).copied(),
                islands.get(&address.node).copied(),
            ) else {
                continue;
            };
            if let Some((_, first)) = played.iter().find(|(held, _)| *held == island) {
                return Err(CompileError::AmbiguousNoteScope {
                    first: *first,
                    second: address.node,
                    scope,
                });
            }
            played.push((island, address.node));
        }

        for address in note_addresses {
            let (Some(scope), Some(island)) = (
                scopes.get(&address.node).copied(),
                islands.get(&address.node).copied(),
            ) else {
                continue;
            };
            let start = note_magnitudes.len();
            let mut has_velocity = false;
            // Every node of the island, in the plan's declaration order, so the expansion a note
            // produces is the same list on every admission of one plan.
            for node in ir.nodes() {
                if islands.get(&node.id()).copied() != Some(island) {
                    continue;
                }
                let (Some(descriptor), Some(slot)) =
                    (ir.descriptor(node.kind()), node_slots.get(&node.id()))
                else {
                    continue;
                };
                for spec in &descriptor.controls {
                    let Some(magnitude) = spec.magnitude else {
                        continue;
                    };
                    let tuning = match magnitude {
                        NoteMagnitude::Velocity => {
                            has_velocity = true;
                            None
                        }
                        // ADR-0026 clause 5: an edge, resolved through nothing.
                        NoteMagnitude::KeyNumber
                        | NoteMagnitude::Trigger
                        | NoteMagnitude::Source(_) => None,
                        NoteMagnitude::Pitch => {
                            let Some(tuning) = ir.tuning_of(scope) else {
                                return Err(CompileError::ScopeWithoutTuning {
                                    node: node.id(),
                                    scope,
                                });
                            };
                            // Deduplicated by comparing the tables themselves: `SOUND-INV-021`
                            // charges one prepared table once however many nodes reference it,
                            // so two scopes naming one scale must not become two tables in the
                            // report. **Not by digest** — that is a 64-bit hash, and a collision
                            // would make the second scope resolve every key through the first
                            // scale. Off the audio thread, once per destination.
                            let index = prepared_tunings
                                .iter()
                                .position(|held: &crate::tuning::PreparedTuning| held == tuning)
                                .unwrap_or_else(|| {
                                    prepared_tunings.push(tuning.clone());
                                    prepared_tunings.len() - 1
                                });
                            Some(crate::plan::TuningSlot::new(plan_id, index))
                        }
                    };
                    // Composed through the control's own slot, so a destination a note reaches
                    // is one a `SetParameter` reaches the same way. A magnitude on a control
                    // with no slot is a declaration the tests forbid; refused here, not skipped.
                    let Some(parameter) = slot_of.get(&(*slot, spec.control)).copied() else {
                        return Err(CompileError::DestinationWithoutSlot { node: node.id() });
                    };
                    let prepared = prepared_slots
                        .get(&node.id())
                        .copied()
                        .ok_or(CompileError::MagnitudeWithoutPreparedRecord { node: node.id() })?;
                    note_magnitudes.push(NoteMagnitudeTarget {
                        node: *slot,
                        prepared: crate::plan::NotePreparedBinding::new(plan_id, *slot, prepared),
                        control: spec.control,
                        parameter,
                        magnitude,
                        tuning,
                    });
                }
            }
            if !has_velocity {
                return Err(CompileError::NoteScopeWithoutVelocity {
                    node: address.node,
                    scope,
                });
            }
            if let Some(target) = note_targets.get_mut(address.slot.index()) {
                target.magnitudes = crate::plan::NoteMagnitudeRange::new(
                    start,
                    note_magnitudes.len().saturating_sub(start),
                );
            }
        }
        Ok(())
    }
}
