//! Joins instrument graphs into one project graph.
use super::*;

pub(crate) struct ProjectGraphIr {
    pub(crate) ir: GraphIr,
    pub(crate) gates: NativeBindings<InstrumentId, CoreNode>,
    pub(crate) authored: NativeBindings<NodeId, CoreNode>,
    pub(crate) derived: NativeBindings<DerivedNodeIdentity, CoreNode>,
    pub(crate) modulations: Vec<LoweredModulation>,
    pub(crate) dispositions: Vec<Disposition>,
    pub(super) quote: ProjectGraphQuote,
}

impl ProjectGraphIr {
    /// One complete returned raw owner; no Core plan or captured bank survives.
    pub(super) fn retained_backing_bytes(&self) -> Result<RuntimeBytes> {
        let mut total = amount::<Self>(1, "project IR owner header")?;
        for term in [
            RuntimeBytes::new(self.ir.storage_backing_bytes()?.get()),
            self.gates.heap_bytes()?,
            self.authored.heap_bytes()?,
            self.derived.heap_bytes()?,
            amount::<LoweredModulation>(self.modulations.capacity(), "project modulation records")?,
            amount::<Disposition>(self.dispositions.capacity(), "project dispositions")?,
            amount::<VoiceGroup>(
                self.ir.declarations().voice_groups.capacity(),
                "project voice groups",
            )?,
            amount::<VoiceGroupGrant>(
                self.ir.declarations().voice_group_grants.capacity(),
                "project voice grants",
            )?,
            amount::<NoteProducerDeclaration>(
                self.ir.declarations().note_producers.capacity(),
                "project compiled producer",
            )?,
        ] {
            total = add(total, term)?;
        }
        for map in self.ir.maps() {
            total = add(total, RuntimeBytes::new(map.storage_backing_bytes()?.get()))?;
        }
        for sample in self.ir.samples() {
            total = add(
                total,
                RuntimeBytes::new(sample.storage_backing_bytes()?.get()),
            )?;
        }
        Ok(total)
    }
    #[cfg(test)]
    pub(crate) const fn retained_backing_bound(&self) -> RuntimeBytes {
        self.quote.retained
    }
}

fn relocated_map(
    map: &SampleMap,
    samples: &NativeBindings<SampleRef, SampleRef>,
) -> Result<SampleMap> {
    let mut zones = source_storage::reserve(entries(map.zones().len()), "relocated sampler zones")?;
    for zone in map.zones() {
        let sample = samples
            .get(&zone.sample())
            .copied()
            .ok_or(Fault::ProjectGraph("project sample reference"))?;
        let mut copy = SampleZone::new(sample, zone.root(), zone.region())
            .selected_by_keys(zone.keys())
            .selected_by_velocities(zone.velocities())
            .tuned_by(zone.fine_tune())
            .at_gain(zone.gain());
        if let Some(region) = zone.loop_region() {
            copy = copy.looping(region);
        }
        source_storage::push(&mut zones, copy, "relocated sampler zones")?;
    }
    Ok(match map.selection_policy() {
        SampleSelectionPolicy::Singleton => SampleMap::new(zones),
        SampleSelectionPolicy::FirstMatch => SampleMap::first_match(zones),
    })
}

/// Builds one IR only. No Core compilation, renderer, minter or source execution.
/// `watched` adds the observation points of Mod Grids. They change no audio.
pub(crate) fn prepare(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: &NativeLimits,
    policy: MixPolicy,
    watched: bool,
) -> Result<ProjectGraphIr> {
    check_pcm_profile(host, limits)?;
    if host.capabilities().channel_layout() != ChannelLayout::Stereo {
        return Err(Fault::Project {
            namespace: snapshot.document().data().allocation.namespace(),
            field: "stereo program layout",
        });
    }
    let input = ProjectBindings::prepare(snapshot, requests, limits)?;
    let quote = ProjectGraphQuote::prepare(input, limits, policy)?;
    let mut builder = GraphIr::builder_with_storage(quote.shape)?;
    let mut authored = NativeBindings::prepare(quote.authored, "project authored bindings")?;
    let mut derived = NativeBindings::prepare(quote.derived, "project derived bindings")?;
    let mut gates = NativeBindings::prepare(
        BindingEntries::new(quote.groups.get()),
        "project instrument gates",
    )?;
    let mut groups = source_storage::reserve(quote.groups, "project voice groups")?;
    let mut grants = source_storage::reserve(quote.groups, "project voice grants")?;
    let mut outputs = source_storage::reserve(quote.outputs, "project channel outputs")?;
    let mut samples =
        source_storage::reserve(entries(quote.shape.samples.get()), "project PCM references")?;
    let mut modulations =
        source_storage::reserve(quote.modulation_records, "project modulation identities")?;
    let mut dispositions = source_storage::reserve(quote.dispositions, "project dispositions")?;
    let mut next = 1u32;
    let mut map_base = 0usize;
    let mut master_input = None;
    let mut voices = 0u32;
    let mut maximum = VoiceCount::NONE;
    let mut payload_bytes = 0u64;
    for (ordinal, binding) in input.iter().enumerate() {
        let binding = binding?;
        let part = lower_graph_ir(snapshot, &binding, host, limits, policy)?;
        let instrument =
            LogicalInstrumentIdentity::new(namespace(snapshot), binding.instance.id.as_u64())?;
        let scope = ExecutionScope::InstrumentVoice(instrument);
        let channel = ChannelTag::new(
            u16::try_from(ordinal).map_err(|_| Fault::Overflow("project channel grouping key"))?,
        );
        let group_voices = VoiceCount::measured(binding.instance.performance.max_voices.as_u32());
        maximum = maximum.max(group_voices);
        voices = voices
            .checked_add(group_voices.get())
            .ok_or(Fault::Overflow("project voices"))?;
        source_storage::push(
            &mut groups,
            VoiceGroup::new(instrument, group_voices)?,
            "project voice groups",
        )?;
        source_storage::push(
            &mut grants,
            VoiceGroupGrant::new(
                instrument,
                ProducerId::new(0),
                HeldNoteCount::measured(group_voices.get()),
            )?
            .with_stealing(stealing_policy(binding.instance)?),
            "project voice grants",
        )?;
        let mut remap = NativeBindings::prepare(
            BindingEntries::new(part.ir.nodes().len()),
            "project node relocation",
        )?;
        let mut sample_remap = NativeBindings::prepare(
            BindingEntries::new(part.ir.samples().len()),
            "project sample relocation",
        )?;
        for (index, sample) in part.ir.samples().iter().enumerate() {
            let existing = samples
                .iter()
                .position(|old: &perty_engine::sample::PreparedSample| {
                    old.digest() == sample.digest()
                        && old.channels() == sample.channels()
                        && old.rate() == sample.rate()
                        && old.frames().len() == sample.frames().len()
                        && old
                            .frames()
                            .iter()
                            .zip(sample.frames())
                            .all(|(a, b)| a.to_bits() == b.to_bits())
                });
            let global = match existing {
                Some(index) => index,
                None => {
                    let bytes = sample
                        .frames()
                        .len()
                        .checked_mul(size_of::<f32>())
                        .and_then(|n| u64::try_from(n).ok())
                        .ok_or(Fault::Overflow("project decoded PCM"))?;
                    payload_bytes = payload_bytes
                        .checked_add(bytes)
                        .ok_or(Fault::Overflow("project decoded PCM"))?;
                    if payload_bytes > limits.pcm.get() {
                        return Err(Fault::ProjectPcmLimit {
                            required: PreparedBytes::measured(payload_bytes),
                            limit: limits.pcm,
                        });
                    }
                    let index = samples.len();
                    source_storage::push(&mut samples, sample.clone(), "project PCM references")?;
                    builder = builder.sample(sample.clone());
                    index
                }
            };
            if sample_remap
                .insert(
                    SampleRef::new(
                        u32::try_from(index).map_err(|_| Fault::Overflow("part sample index"))?,
                    ),
                    SampleRef::new(
                        u32::try_from(global)
                            .map_err(|_| Fault::Overflow("project sample index"))?,
                    ),
                )?
                .is_some()
            {
                return Err(Fault::ProjectGraph("duplicate part sample index"));
            }
        }
        for map in part.ir.maps() {
            builder = builder.sample_map(relocated_map(map, &sample_remap)?);
        }
        for node in part.ir.nodes() {
            if ordinal > 0 && node.scope() == ExecutionScope::Global {
                continue;
            }
            let id = CoreNode::new(next);
            next = next
                .checked_add(1)
                .ok_or(Fault::Overflow("project Core node address"))?;
            if remap.insert(node.id(), id)?.is_some() {
                return Err(Fault::ProjectGraph("duplicate part node address"));
            }
            if matches!(
                node.kind(),
                IrNodeKind::Script { .. }
                    | IrNodeKind::AudioScript { .. }
                    | IrNodeKind::NoteScript { .. }
            ) {
                continue;
            }
            let scope = match node.scope() {
                ExecutionScope::Voice => scope,
                ExecutionScope::Channel(_) => ExecutionScope::Channel(channel),
                other => other,
            };
            let mut kind = node.kind();
            if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } = &mut kind
            {
                *map = SampleMapRef::new(
                    u32::try_from(sum(map_base, map.index(), "project sampler map address")?)
                        .map_err(|_| Fault::Overflow("project sampler map address"))?,
                );
            }
            builder = match (node.logical_identity(), node.derived_identity()) {
                (Some(logical), None) => builder.logical_node(id, logical, kind, scope),
                (None, Some(logical)) => builder.derived_node(id, logical, kind, scope),
                (None, None) => builder.node(id, kind, scope),
                _ => return Err(Fault::ProjectGraph("conflicting project node identities")),
            };
        }
        for program in part.ir.scripts() {
            let relocated = program
                .remap_nodes(|old| remap.get(&old).copied())
                .ok_or(Fault::ProjectGraph("project script relocation"))?;
            builder = builder.script(relocated, scope);
        }
        let address = |node| {
            remap
                .get(&node)
                .copied()
                .ok_or(Fault::ProjectGraph("project node relocation"))
        };
        let mut output = None;
        for edge in part.ir.edges() {
            let from = part
                .ir
                .node(edge.from().0)
                .ok_or(Fault::ProjectGraph("part edge source"))?;
            let to = part
                .ir
                .node(edge.to().0)
                .ok_or(Fault::ProjectGraph("part edge target"))?;
            if matches!(
                to.kind(),
                IrNodeKind::Script { .. }
                    | IrNodeKind::AudioScript { .. }
                    | IrNodeKind::NoteScript { .. }
            ) {
                continue;
            }
            if from.scope() != ExecutionScope::Global && to.scope() == ExecutionScope::Global {
                if output.replace(address(from.id())?).is_some() {
                    return Err(Fault::ProjectGraph("multiple instrument outputs"));
                }
                if ordinal == 0 {
                    master_input = Some(address(to.id())?);
                }
                continue;
            }
            if ordinal > 0
                && (from.scope() == ExecutionScope::Global || to.scope() == ExecutionScope::Global)
            {
                continue;
            }
            builder = builder.connect(
                (address(edge.from().0)?, edge.from().1),
                (address(edge.to().0)?, edge.to().1),
                edge.domain(),
            );
        }
        source_storage::push(
            &mut outputs,
            output.ok_or(Fault::ProjectGraph("missing instrument output"))?,
            "project channel outputs",
        )?;
        for route in &part.modulations {
            let ir = route.ir();
            builder = match ir.source_kind() {
                perty_engine::ir::IrModulationSource::Signal { node, port, timing } => builder
                    .modulate_with_timing(
                        (address(node)?, port),
                        (address(ir.target().0)?, ir.target().1),
                        ir.depth(),
                        timing,
                    ),
                perty_engine::ir::IrModulationSource::Parameter {
                    node,
                    parameter,
                    read,
                } => builder.modulate_from_parameter(
                    (address(node)?, parameter),
                    read,
                    (address(ir.target().0)?, ir.target().1),
                    ir.depth(),
                ),
            };
            source_storage::push(
                &mut modulations,
                route.identity(),
                "project modulation identities",
            )?;
        }
        for (key, value) in part.authored.iter() {
            if let Some(value) = remap.get(value).copied()
                && authored.insert(*key, value)?.is_some()
            {
                return Err(unsupported(*key, "duplicate project authored identity"));
            }
            if remap.get(value).is_none()
                && !(ordinal > 0
                    && part
                        .ir
                        .node(*value)
                        .is_some_and(|node| node.scope() == ExecutionScope::Global))
            {
                return Err(Fault::ProjectGraph("missing authored node relocation"));
            }
        }
        for (key, value) in part.derived.iter() {
            if let Some(value) = remap.get(value).copied()
                && derived.insert(*key, value)?.is_some()
            {
                return Err(unsupported(
                    binding.instance.id,
                    "duplicate project derived identity",
                ));
            }
            if remap.get(value).is_none()
                && !(ordinal > 0
                    && part
                        .ir
                        .node(*value)
                        .is_some_and(|node| node.scope() == ExecutionScope::Global))
            {
                return Err(Fault::ProjectGraph("missing derived node relocation"));
            }
        }
        if gates
            .insert(binding.instance.id, address(part.gate)?)?
            .is_some()
        {
            return Err(unsupported(
                binding.instance.id,
                "duplicate instrument target",
            ));
        }
        let tuning = part
            .ir
            .tuning_of(ExecutionScope::Voice)
            .ok_or_else(|| unsupported(binding.instance.id, "instrument tuning"))?;
        let glide = part.ir.scope_glide(ExecutionScope::Voice);
        builder = builder.instrument_performance(
            scope,
            tuning.clone(),
            glide,
            part.ir.scope_rate(ExecutionScope::Voice),
            part.ir.scope_allocation(ExecutionScope::Voice),
        );
        for disposition in part.dispositions {
            if !dispositions.contains(&disposition) {
                source_storage::push(&mut dispositions, disposition, "project dispositions")?;
            }
        }
        map_base = sum(map_base, part.ir.maps().len(), "project sampler map base")?;
    }
    let data = snapshot.document().data();
    let ns = namespace(snapshot);
    let mut return_sums =
        NativeBindings::<BusId, CoreNode>::prepare(quote.returns, "project return bus sums")?;
    for (bus_ordinal, bus) in data.returns.iter().enumerate() {
        let bus_tag = BusTag::new(
            u16::try_from(bus_ordinal)
                .map_err(|_| Fault::Overflow("project return bus grouping key"))?,
        );
        let owner = LogicalBusIdentity::new(ns, bus.id.as_u64())?;
        let sum_identity = DerivedNodeIdentity::new(DerivedNodeRole::ReturnInputSum { owner })?;
        let sum_node = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("return bus sum node address"))?;
        builder = builder.derived_node(
            sum_node,
            sum_identity,
            IrNodeKind::Mix,
            ExecutionScope::Bus(bus_tag),
        );
        if derived.insert(sum_identity, sum_node)?.is_some() {
            return Err(unsupported(bus.id, "duplicate return bus sum identity"));
        }
        if return_sums.insert(bus.id, sum_node)?.is_some() {
            return Err(unsupported(bus.id, "duplicate return bus identity"));
        }
    }
    for (bus_ordinal, bus) in data.returns.iter().enumerate() {
        let bus_tag = BusTag::new(
            u16::try_from(bus_ordinal)
                .map_err(|_| Fault::Overflow("project return bus grouping key"))?,
        );
        let bus_scope = ExecutionScope::Bus(bus_tag);
        let owner = LogicalBusIdentity::new(ns, bus.id.as_u64())?;
        let sum_node = *return_sums
            .get(&bus.id)
            .ok_or_else(|| unsupported(bus.id, "missing return bus sum"))?;
        let chain =
            effects::PreparedChain::prepare(&bus.effects, &bus.effect_order, bus_scope, ns)?;
        let (next_builder, previous) = chain.emit(builder, sum_node, &mut next, &mut authored)?;
        builder = next_builder;
        for item in chain.dispositions() {
            if !dispositions.contains(item) {
                source_storage::push(&mut dispositions, item.clone(), "project dispositions")?;
            }
        }
        let mix_identity = DerivedNodeIdentity::new(DerivedNodeRole::ReturnMix { owner })?;
        let mix_node = CoreNode::new(next);
        next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("return bus mix node address"))?;
        builder = builder
            .derived_node(
                mix_node,
                mix_identity,
                IrNodeKind::Channel {
                    fader: amplitude(bus.mix.volume.as_normalized().as_f32())?,
                    pan: pan(bus.mix.pan.as_f32())?,
                    muted: bus.mix.mute,
                },
                bus_scope,
            )
            .connect(
                (previous, PortId::FIRST),
                (mix_node, PortId::FIRST),
                SignalDomain::Audio,
            );
        if derived.insert(mix_identity, mix_node)?.is_some() {
            return Err(unsupported(bus.id, "duplicate return bus mix identity"));
        }
        let terminal = if policy == MixPolicy::V1Saturation {
            let limiter_identity =
                DerivedNodeIdentity::new(DerivedNodeRole::ReturnLimiter { owner })?;
            let limiter_node = CoreNode::new(next);
            next = next
                .checked_add(1)
                .ok_or(Fault::Overflow("return bus limiter node address"))?;
            builder = builder
                .derived_node(
                    limiter_node,
                    limiter_identity,
                    IrNodeKind::SoftClip,
                    bus_scope,
                )
                .connect(
                    (mix_node, PortId::FIRST),
                    (limiter_node, PortId::FIRST),
                    SignalDomain::Audio,
                );
            if derived.insert(limiter_identity, limiter_node)?.is_some() {
                return Err(unsupported(bus.id, "duplicate return bus limiter identity"));
            }
            limiter_node
        } else {
            mix_node
        };
        source_storage::push(&mut outputs, terminal, "project channel outputs")?;
        for send in &bus.sends {
            let target_sum = *return_sums
                .get(&send.target)
                .ok_or_else(|| unsupported(send.target, "return send target bus"))?;
            let target_owner = LogicalBusIdentity::new(ns, send.target.as_u64())?;
            let send_identity = DerivedNodeIdentity::new(DerivedNodeRole::ReturnSend {
                owner,
                target: target_owner,
            })?;
            let send_node = CoreNode::new(next);
            next = next
                .checked_add(1)
                .ok_or(Fault::Overflow("return send node address"))?;
            builder = builder
                .derived_node(
                    send_node,
                    send_identity,
                    IrNodeKind::Send {
                        level: amplitude(send.level.as_normalized().as_f32())?,
                        muted: !send.enabled,
                    },
                    bus_scope,
                )
                .connect(
                    (terminal, PortId::FIRST),
                    (send_node, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (send_node, PortId::FIRST),
                    (target_sum, PortId::FIRST),
                    SignalDomain::Audio,
                );
            if derived.insert(send_identity, send_node)?.is_some() {
                return Err(unsupported(bus.id, "duplicate return send identity"));
            }
        }
    }
    let mut channels = input.iter().count();
    for (ordinal, binding) in input.iter().enumerate() {
        let binding = binding?;
        let instance = binding.instance;
        for track in binding.tracks() {
            if track.sends.is_empty() {
                continue;
            }
            let channel = if binding.shares_instrument() {
                channels = sum(channels, 1, "project channel grouping key")?;
                channels - 1
            } else {
                ordinal
            };
            let scope = ExecutionScope::Channel(ChannelTag::new(
                u16::try_from(channel)
                    .map_err(|_| Fault::Overflow("project channel grouping key"))?,
            ));
            let pre_strip = if binding.shares_instrument() {
                let (next_builder, tap) = send_chains::emit(
                    builder,
                    snapshot,
                    (instance, track),
                    scope,
                    &mut next,
                    &mut derived,
                )?;
                builder = next_builder;
                tap
            } else if let Some(last) = instance.channel.insert_order.last() {
                *authored
                    .get(last)
                    .ok_or_else(|| unsupported(*last, "send pre-fader channel insert"))?
            } else {
                let owner = LogicalInstrumentIdentity::new(ns, instance.id.as_u64())?;
                let identity = DerivedNodeIdentity::new(DerivedNodeRole::InstanceTrim { owner })?;
                *derived
                    .get(&identity)
                    .ok_or_else(|| unsupported(instance.id, "send pre-fader instance trim"))?
            };
            let track_owner = LogicalTrackIdentity::new(ns, track.id.as_u64())?;
            for send in &track.sends {
                let target_sum = *return_sums
                    .get(&send.target)
                    .ok_or_else(|| unsupported(send.target, "track send target bus"))?;
                let target_owner = LogicalBusIdentity::new(ns, send.target.as_u64())?;
                let send_identity = DerivedNodeIdentity::new(DerivedNodeRole::TrackSend {
                    owner: track_owner,
                    target: target_owner,
                })?;
                let send_node = CoreNode::new(next);
                next = next
                    .checked_add(1)
                    .ok_or(Fault::Overflow("track send node address"))?;
                let kind = if send.pre_fader {
                    IrNodeKind::Send {
                        level: amplitude(send.level.as_normalized().as_f32())?,
                        muted: !send.enabled,
                    }
                } else {
                    IrNodeKind::PostFaderSend {
                        fader: amplitude(instance.channel.mix.volume.as_normalized().as_f32())?,
                        pan: pan(instance.channel.mix.pan.as_f32())?,
                        muted: instance.channel.mix.mute || !send.enabled,
                        level: amplitude(send.level.as_normalized().as_f32())?,
                    }
                };
                builder = builder
                    .derived_node(send_node, send_identity, kind, scope)
                    .connect(
                        (pre_strip, PortId::FIRST),
                        (send_node, PortId::FIRST),
                        SignalDomain::Audio,
                    )
                    .connect(
                        (send_node, PortId::FIRST),
                        (target_sum, PortId::FIRST),
                        SignalDomain::Audio,
                    );
                if derived.insert(send_identity, send_node)?.is_some() {
                    return Err(unsupported(track.id, "duplicate track send identity"));
                }
            }
        }
    }
    for binding in input.iter() {
        let instance = binding?.instance;
        if instance.performance.sidechain.as_ref().is_some_and(|tap| {
            tap.owner != perty_project::document::AudioTapOwner::Channel(instance.channel.id)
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
        builder = effects::connect_detectors(
            builder,
            snapshot,
            instance,
            &authored,
            &derived,
            effects::Detectors::Sends,
        )?;
    }
    let master = LogicalBusIdentity::new(
        namespace(snapshot),
        snapshot.document().data().master.id.as_u64(),
    )?;
    let sum_identity = DerivedNodeIdentity::new(DerivedNodeRole::MasterInputSum { owner: master })?;
    let sum_node = CoreNode::new(next);
    next = next
        .checked_add(1)
        .ok_or(Fault::Overflow("master sum node address"))?;
    builder = builder.derived_node(
        sum_node,
        sum_identity,
        IrNodeKind::Mix,
        ExecutionScope::Global,
    );
    for output in outputs {
        builder = builder.connect(
            (output, PortId::FIRST),
            (sum_node, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    if let Some(master_input) = master_input {
        builder = builder.connect(
            (sum_node, PortId::FIRST),
            (master_input, PortId::FIRST),
            SignalDomain::Audio,
        );
    } else {
        builder = empty_master(
            builder,
            sum_node,
            &mut next,
            snapshot,
            policy,
            (&mut authored, &mut derived),
            &mut dispositions,
        )?;
    }
    if derived.insert(sum_identity, sum_node)?.is_some() {
        return Err(Fault::ProjectGraph("duplicate project master sum"));
    }
    builder = mod_grids::emit(
        builder,
        &mut next,
        snapshot,
        &authored,
        &mut derived,
        &mut modulations,
        mod_grids::ModGridQuote {
            watched: if watched {
                quote.mod_grids.watched
            } else {
                mod_grids::ModGridQuote::default().watched
            },
            ..quote.mod_grids
        },
    )?;
    let mut producers = source_storage::reserve(entries(1), "project compiled producer")?;
    source_storage::push(
        &mut producers,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(voices),
            simultaneous_holds: EventCount::NONE,
        },
        "project compiled producer",
    )?;
    let delay_clock = if builder.needs_delay_clock() {
        Some(std::sync::Arc::new(sources::tempo(
            snapshot,
            host,
            limits.clock,
        )?))
    } else {
        None
    };
    let ir = ir_storage::checked_ir(
        builder
            .declaring(PlanDeclarations {
                delay_clock,
                note_producers: producers,
                held_notes: HeldNoteCount::measured(voices),
                voices_per_instrument: maximum,
                stealing: quote.stealing,
                voice_groups: groups,
                voice_group_grants: grants,
                ..PlanDeclarations::default()
            })
            .build(),
    )?;
    if quote.core.shape().ir().scripts.get() > 0 {
        quote.core.check_graph_allowing_scripts(&ir)?;
    } else {
        quote.core.check_graph(&ir)?;
    }
    #[cfg(test)]
    {
        let actual = perty_engine::compile::storage::CompilationStorageQuote::for_graph(&ir)?;
        assert!(
            quote.core.construction_backing_bound().get()
                >= actual.construction_backing_bound().get()
        );
        assert!(quote.core.retained_backing_bound().get() >= actual.retained_backing_bound().get());
    }
    if modulations.len() != ir.modulations().len() {
        return Err(Fault::ProjectGraph("project modulation metadata"));
    }
    let mut lowered =
        source_storage::reserve(quote.modulation_records, "project lowered modulations")?;
    for (identity, route) in modulations.into_iter().zip(ir.modulations()) {
        source_storage::push(
            &mut lowered,
            LoweredModulation::new(identity, *route),
            "project lowered modulations",
        )?;
    }
    let result = ProjectGraphIr {
        ir,
        gates,
        authored,
        derived,
        modulations: lowered,
        dispositions,
        quote,
    };
    if result.retained_backing_bytes()?.as_u64() > quote.retained.as_u64() {
        return Err(Fault::ProjectGraph("returned IR backing exceeds quote"));
    }
    Ok(result)
}

// An empty arrangement still has its real authored master. No voice, instrument
// or note target is manufactured to keep the device clock and recording alive.
fn empty_master(
    builder: perty_engine::ir::GraphIrBuilder,
    input: CoreNode,
    next: &mut u32,
    snapshot: &ProjectSnapshot,
    policy: MixPolicy,
    bindings: (
        &mut NativeBindings<NodeId, CoreNode>,
        &mut NativeBindings<DerivedNodeIdentity, CoreNode>,
    ),
    dispositions: &mut Vec<Disposition>,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    let (authored, derived) = bindings;
    let data = snapshot.document().data();
    let owner = LogicalBusIdentity::new(namespace(snapshot), data.master.id.as_u64())?;
    let chain = effects::PreparedChain::prepare(
        &data.master.effects,
        &data.master.effect_order,
        ExecutionScope::Global,
        namespace(snapshot),
    )?;
    let (mut builder, mut previous) = chain.emit(builder, input, next, authored)?;
    let (gain, disposition) = master_gain(snapshot)?;
    source_storage::push(
        dispositions,
        Disposition::UnqualifiedWholePerformance,
        "empty master dispositions",
    )?;
    for item in chain.dispositions() {
        source_storage::push(dispositions, item.clone(), "empty master dispositions")?;
    }
    if let Some(item) = disposition {
        source_storage::push(dispositions, item, "empty master dispositions")?;
    }
    for stage in performance_stages(policy) {
        let (role, kind) = match stage {
            PerformanceStage::MasterFader => (
                DerivedNodeRole::MasterFader { owner },
                if mod_grids::targets_master_volume_runtime(snapshot) {
                    IrNodeKind::MasterGain { level: gain }
                } else {
                    IrNodeKind::Trim { level: gain }
                },
            ),
            PerformanceStage::MasterLimiter => (
                DerivedNodeRole::MasterLimiter { owner },
                IrNodeKind::HardClamp,
            ),
            PerformanceStage::MasterMonitor => (
                DerivedNodeRole::MasterMonitor { owner },
                IrNodeKind::StereoMonitor,
            ),
            PerformanceStage::Output => (
                DerivedNodeRole::GraphOutput {
                    owner: LogicalGraphIdentity::new(
                        namespace(snapshot),
                        data.master.effects.id.as_u64(),
                    )?,
                },
                IrNodeKind::Output,
            ),
            _ => continue,
        };
        let id = CoreNode::new(*next);
        *next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("empty master node address"))?;
        let identity = DerivedNodeIdentity::new(role)?;
        builder = builder
            .derived_node(id, identity, kind, ExecutionScope::Global)
            .connect(
                (previous, PortId::FIRST),
                (id, PortId::FIRST),
                SignalDomain::Audio,
            );
        if derived.insert(identity, id)?.is_some() {
            return Err(Fault::ProjectGraph("duplicate empty master identity"));
        }
        previous = id;
    }
    Ok(builder)
}
