//! Joins instrument graphs into one project graph.
use super::*;

pub(crate) struct ProjectGraphIr {
    pub(crate) ir: GraphIr,
    pub(crate) gates: BTreeMap<InstrumentId, CoreNode>,
    pub(crate) authored: BTreeMap<NodeId, CoreNode>,
    pub(crate) derived: BTreeMap<DerivedNodeIdentity, CoreNode>,
    pub(crate) modulations: Vec<LoweredModulation>,
    pub(crate) dispositions: Vec<Disposition>,
}

fn relocated_map(map: &SampleMap, samples: &BTreeMap<SampleRef, SampleRef>) -> Result<SampleMap> {
    let mut zones = Vec::new();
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
        zones.push(copy);
    }
    Ok(match map.selection_policy() {
        SampleSelectionPolicy::Singleton => SampleMap::new(zones),
        SampleSelectionPolicy::FirstMatch => SampleMap::first_match(zones),
    })
}

struct ProjectSamples {
    samples: Vec<perty_engine::sample::PreparedSample>,
    payload_bytes: u64,
    limit: PreparedBytes,
}

impl ProjectSamples {
    fn new(limit: PreparedBytes) -> Self {
        Self {
            samples: Vec::new(),
            payload_bytes: 0,
            limit,
        }
    }

    fn merge(
        &mut self,
        mut builder: perty_engine::ir::GraphIrBuilder,
        incoming: &[perty_engine::sample::PreparedSample],
    ) -> Result<(
        perty_engine::ir::GraphIrBuilder,
        BTreeMap<SampleRef, SampleRef>,
    )> {
        let mut sample_remap = BTreeMap::new();
        for (index, sample) in incoming.iter().enumerate() {
            let existing =
                self.samples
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
                    self.payload_bytes = self
                        .payload_bytes
                        .checked_add(bytes)
                        .ok_or(Fault::Overflow("project decoded PCM"))?;
                    if self.payload_bytes > self.limit.get() {
                        return Err(Fault::ProjectPcmLimit {
                            required: PreparedBytes::measured(self.payload_bytes),
                            limit: self.limit,
                        });
                    }
                    let index = self.samples.len();
                    self.samples.push(sample.clone());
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
                )
                .is_some()
            {
                return Err(Fault::ProjectGraph("duplicate part sample index"));
            }
        }
        Ok((builder, sample_remap))
    }

    fn prepare_chain(
        &mut self,
        builder: perty_engine::ir::GraphIrBuilder,
        effects_chain: &perty_project::graph::EffectChain,
        scope: ExecutionScope,
        snapshot: &ProjectSnapshot,
        host: HostProfile,
    ) -> Result<(perty_engine::ir::GraphIrBuilder, effects::PreparedChain)> {
        let mut chain_bank = SamplerResourceBank::new(snapshot, self.limit);
        let mut chain = effects::PreparedChain::prepare(
            effects_chain,
            scope,
            namespace(snapshot),
            &mut chain_bank,
            host,
        )?;
        let (builder, chain_remap) = self.merge(builder, chain_bank.samples())?;
        chain.remap_samples(&chain_remap)?;
        Ok((builder, chain))
    }
}

fn remap_kind_samples(kind: &mut IrNodeKind, map: &BTreeMap<SampleRef, SampleRef>) -> Result<()> {
    match kind {
        IrNodeKind::GranularOsc { settings } => {
            if let perty_engine::voice::GrainSourceKind::Sample { sample, .. } =
                &mut settings.source
            {
                *sample = *map
                    .get(sample)
                    .ok_or(Fault::ProjectGraph("project granular sample relocation"))?;
            }
        }
        IrNodeKind::Wavetable { settings } => {
            if let perty_engine::voice::WavetableSource::Sample { sample, .. } =
                &mut settings.source
            {
                *sample = *map
                    .get(sample)
                    .ok_or(Fault::ProjectGraph("project wavetable sample relocation"))?;
            }
        }
        IrNodeKind::Convolver { settings } => {
            if let perty_engine::inserts::ConvolverSource::Sample { sample, .. } =
                &mut settings.source
            {
                *sample = *map
                    .get(sample)
                    .ok_or(Fault::ProjectGraph("project convolver sample relocation"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Builds one IR only. No Core compilation, renderer, minter or source execution.
pub(crate) fn prepare(
    snapshot: &ProjectSnapshot,
    requests: &[PlacementSourceRequest],
    host: HostProfile,
    limits: &NativeLimits,
    extras: &Extras,
) -> Result<ProjectGraphIr> {
    check_pcm_profile(host, limits)?;
    if host.capabilities().channel_layout() != ChannelLayout::Stereo {
        return Err(Fault::Project {
            namespace: snapshot.document().data().allocation.namespace(),
            field: "stereo program layout",
        });
    }
    let input = ProjectBindings::prepare(snapshot, requests, limits)?;
    let stealing = check_project(input, limits)?;
    let mut builder = GraphIr::builder();
    let mut authored = BTreeMap::new();
    let mut derived = BTreeMap::new();
    let mut gates = BTreeMap::new();
    let mut groups = Vec::new();
    let mut grants = Vec::new();
    let mut outputs = Vec::new();
    let mut samples = ProjectSamples::new(limits.pcm);
    let mut modulations = Vec::new();
    let mut dispositions = Vec::new();
    let mut next = 1u32;
    let mut map_base = 0usize;
    let mut master_input = None;
    let mut voices = 0u32;
    let mut maximum = VoiceCount::NONE;
    for (ordinal, binding) in input.iter().enumerate() {
        let binding = binding?;
        let part = lower_project_part(snapshot, &binding, host, limits)
            .map_err(|fault| fault.in_part(Part::Instrument(binding.instance.id)))?;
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
        groups.push(VoiceGroup::new(instrument, group_voices)?);
        grants.push(
            VoiceGroupGrant::new(
                instrument,
                ProducerId::new(0),
                HeldNoteCount::measured(group_voices.get()),
            )?
            .with_stealing(stealing_policy(binding.instance)),
        );
        let mut remap = BTreeMap::new();
        let (next_builder, sample_remap) = samples.merge(builder, part.ir.samples())?;
        builder = next_builder;
        for map in part.ir.maps() {
            builder = builder.sample_map(relocated_map(map, &sample_remap)?);
        }
        for node in part.ir.nodes() {
            // The parts share the master, but each has its own clocks.
            let own = node.derived_identity().is_some_and(|identity| {
                matches!(identity.role(), DerivedNodeRole::InstrumentTransport { .. })
            });
            if ordinal > 0 && node.scope() == ExecutionScope::Global && !own {
                continue;
            }
            let id = CoreNode::new(next);
            next = next
                .checked_add(1)
                .ok_or(Fault::Overflow("project Core node address"))?;
            if remap.insert(node.id(), id).is_some() {
                return Err(Fault::ProjectGraph("duplicate part node address"));
            }
            if matches!(
                node.kind(),
                IrNodeKind::Script { .. } | IrNodeKind::AudioScript { .. }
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
            remap_kind_samples(&mut kind, &sample_remap)?;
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
                IrNodeKind::Script { .. } | IrNodeKind::AudioScript { .. }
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
            let connect = match edge.is_delayed() {
                true => perty_engine::ir::GraphIrBuilder::connect_delayed,
                false => perty_engine::ir::GraphIrBuilder::connect,
            };
            builder = connect(
                builder,
                (address(edge.from().0)?, edge.from().1),
                (address(edge.to().0)?, edge.to().1),
                edge.domain(),
            );
        }
        outputs.push(output.ok_or(Fault::ProjectGraph("missing instrument output"))?);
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
            modulations.push(route.identity());
        }
        for (key, value) in part.authored.iter() {
            if let Some(value) = remap.get(value).copied()
                && authored.insert(*key, value).is_some()
            {
                return Err(unsupported(*key, "duplicate project authored identity"));
            }
            if !remap.contains_key(value)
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
                && derived.insert(*key, value).is_some()
            {
                return Err(unsupported(
                    binding.instance.id,
                    "duplicate project derived identity",
                ));
            }
            if !remap.contains_key(value)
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
            .insert(binding.instance.id, address(part.gate)?)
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
            note(&mut dispositions, disposition);
        }
        map_base = sum(map_base, part.ir.maps().len(), "project sampler map base")?;
    }
    let data = snapshot.document().data();
    let ns = namespace(snapshot);
    let mut return_sums = BTreeMap::<BusId, CoreNode>::new();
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
        if derived.insert(sum_identity, sum_node).is_some() {
            return Err(unsupported(bus.id, "duplicate return bus sum identity"));
        }
        if return_sums.insert(bus.id, sum_node).is_some() {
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
        let (next_builder, chain) =
            samples.prepare_chain(builder, &bus.effects, bus_scope, snapshot, host)?;
        let (next_builder, previous) =
            chain.emit(next_builder, sum_node, &mut next, &mut authored)?;
        builder = next_builder;
        for item in chain.dispositions() {
            if !dispositions.contains(item) {
                dispositions.push(item.clone());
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
                    pan: bus.mix.pan.as_bipolar(),
                    muted: bus.mix.mute,
                },
                bus_scope,
            )
            .connect(
                (previous, PortId::FIRST),
                (mix_node, PortId::FIRST),
                SignalDomain::Audio,
            );
        if derived.insert(mix_identity, mix_node).is_some() {
            return Err(unsupported(bus.id, "duplicate return bus mix identity"));
        }
        let terminal = mix_node;
        outputs.push(terminal);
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
            if derived.insert(send_identity, send_node).is_some() {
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
                let (next_builder, send_chain) = samples.prepare_chain(
                    builder,
                    &instance.channel.inserts,
                    scope,
                    snapshot,
                    host,
                )?;
                let (next_builder, tap) = send_chains::emit(
                    next_builder,
                    snapshot,
                    (instance, track),
                    scope,
                    &mut next,
                    &mut derived,
                    send_chain,
                )?;
                builder = next_builder;
                tap
            } else if let Some(last) = instance.channel.inserts.last_active_id() {
                *authored
                    .get(&last)
                    .ok_or_else(|| unsupported(last, "send pre-fader channel insert"))?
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
                        pan: instance.channel.mix.pan.as_bipolar(),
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
                if derived.insert(send_identity, send_node).is_some() {
                    return Err(unsupported(track.id, "duplicate track send identity"));
                }
            }
        }
    }
    let wiring = effects::DetectorWiring {
        snapshot,
        authored: &authored,
        derived: &derived,
        unheard: &extras.unheard,
    };
    for binding in input.iter() {
        let instance = binding?.instance;
        builder = effects::connect_instrument_detectors(
            builder,
            wiring,
            instance,
            effects::Detectors::Instrument,
            effects::DetectorScope::ExternalOnly,
            &mut dispositions,
        )?;
        builder = effects::connect_instrument_detectors(
            builder,
            wiring,
            instance,
            effects::Detectors::Sends,
            effects::DetectorScope::All,
            &mut dispositions,
        )?;
    }
    for bus in &data.returns {
        builder = effects::connect_chain_detectors(
            builder,
            wiring,
            &bus.effects,
            effects::DetectorListener::Return(bus.id),
            &bus.metadata.name,
            &mut dispositions,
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
            (snapshot, host),
            &mut samples,
            (&mut authored, &mut derived),
            &mut dispositions,
        )?;
    }
    if derived.insert(sum_identity, sum_node).is_some() {
        return Err(Fault::ProjectGraph("duplicate project master sum"));
    }
    let master_wiring = effects::DetectorWiring {
        snapshot,
        authored: &authored,
        derived: &derived,
        unheard: &extras.unheard,
    };
    builder = effects::connect_chain_detectors(
        builder,
        master_wiring,
        &data.master.effects,
        effects::DetectorListener::Master(data.master.id),
        "Master",
        &mut dispositions,
    )?;
    builder = mod_grids::emit(
        builder,
        &mut next,
        (snapshot, host.capabilities().sample_rate()),
        &authored,
        &mut derived,
        (&mut modulations, &mut dispositions),
        mod_grids::Plan::Song {
            watched: extras.watched,
        },
    )?;
    builder = automation::declare(builder, snapshot, &authored, &derived)?;
    let producers = vec![NoteProducerDeclaration {
        compiled: true,
        simultaneous_notes: HeldNoteCount::measured(voices),
        simultaneous_holds: EventCount::NONE,
    }];
    let delay_clock = if builder.needs_delay_clock() {
        Some(std::sync::Arc::new(sources::tempo(
            snapshot,
            host,
            limits.clock,
        )?))
    } else {
        None
    };
    let ir = checked(
        builder
            .declaring(PlanDeclarations {
                delay_clock,
                note_producers: producers,
                held_notes: HeldNoteCount::measured(voices),
                voices_per_instrument: maximum,
                stealing,
                voice_groups: groups,
                voice_group_grants: grants,
                ..PlanDeclarations::default()
            })
            .build(),
    )?;
    if modulations.len() != ir.modulations().len() {
        return Err(Fault::ProjectGraph("project modulation metadata"));
    }
    let mut lowered = Vec::new();
    for (identity, route) in modulations.into_iter().zip(ir.modulations()) {
        lowered.push(LoweredModulation::new(identity, *route));
    }
    Ok(ProjectGraphIr {
        ir,
        gates,
        authored,
        derived,
        modulations: lowered,
        dispositions,
    })
}

// An empty arrangement still has its real authored master. No voice, instrument
// or note target is manufactured to keep the device clock and recording alive.
fn empty_master(
    builder: perty_engine::ir::GraphIrBuilder,
    input: CoreNode,
    next: &mut u32,
    context: (&ProjectSnapshot, HostProfile),
    samples: &mut ProjectSamples,
    bindings: (
        &mut BTreeMap<NodeId, CoreNode>,
        &mut BTreeMap<DerivedNodeIdentity, CoreNode>,
    ),
    dispositions: &mut Vec<Disposition>,
) -> Result<perty_engine::ir::GraphIrBuilder> {
    let (snapshot, host) = context;
    let (authored, derived) = bindings;
    let data = snapshot.document().data();
    let owner = LogicalBusIdentity::new(namespace(snapshot), data.master.id.as_u64())?;
    let (builder, chain) = samples.prepare_chain(
        builder,
        &data.master.effects,
        ExecutionScope::Global,
        snapshot,
        host,
    )?;
    let (mut builder, mut previous) = chain.emit(builder, input, next, authored)?;
    let gain = master_gain(snapshot)?;
    dispositions.push(Disposition::UnqualifiedWholePerformance);
    for item in chain.dispositions() {
        dispositions.push(item.clone());
    }
    for stage in performance_stages() {
        let (role, kind) = match stage {
            PerformanceStage::MasterFader => (
                DerivedNodeRole::MasterFader { owner },
                mod_grids::master_fader(snapshot, gain),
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
        if derived.insert(identity, id).is_some() {
            return Err(Fault::ProjectGraph("duplicate empty master identity"));
        }
        previous = id;
    }
    Ok(builder)
}
