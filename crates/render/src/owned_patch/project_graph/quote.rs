//! Bounds the storage of the whole graph.
use super::*;

#[derive(Clone, Copy)]
pub(in super::super) struct ProjectGraphQuote {
    pub(in super::super) shape: IrStorageShape,
    pub(in super::super) core: NativeCompilationStorageQuote,
    pub(in super::super) groups: SourceStorageEntries,
    pub(in super::super) outputs: SourceStorageEntries,
    pub(in super::super) returns: BindingEntries,
    pub(in super::super) authored: BindingEntries,
    pub(in super::super) derived: BindingEntries,
    pub(in super::super) dispositions: SourceStorageEntries,
    pub(super) modulation_records: SourceStorageEntries,
    pub(in super::super) construction: RuntimeBytes,
    pub(in super::super) retained: RuntimeBytes,
    pub(in super::super) pcm: RuntimeBytes,
    pub(in super::super) voices: VoiceCount,
    pub(in super::super) stealing: StealingPolicy,
    pub(super) mod_grids: mod_grids::ModGridQuote,
}

impl ProjectGraphQuote {
    pub(in super::super) fn for_compiler(
        input: ProjectBindings<'_>,
        limits: &NativeLimits,
        policy: MixPolicy,
        ownership: VoiceOwnership,
    ) -> Result<Self> {
        match ownership {
            VoiceOwnership::Exclusive => Self::prepare(input, limits, policy),
            #[cfg(all(test, feature = "mixed-source-rehearsal"))]
            VoiceOwnership::Mixed(_) => Err(Fault::Project {
                namespace: input.snapshot.document().data().allocation.namespace(),
                field: "multi-instrument live binding and source grants",
            }),
        }
    }
    pub(in super::super) fn prepare(
        input: ProjectBindings<'_>,
        limits: &NativeLimits,
        policy: MixPolicy,
    ) -> Result<Self> {
        check_pcm_upper_bound(input, limits.pcm, limits.pcm_profile)?;
        let mut shape = IrStorageShape::default();
        let mut count = 0usize;
        let mut voices = 0u32;
        let mut stealing = StealingPolicy::None;
        let mut authored = 0usize;
        let mut derived = 1usize; // The one master input sum.
        let mut dispositions = 0usize;
        let mut zone_entries = 0usize;
        let mut max_zones = 0usize;
        let mut construction = RuntimeBytes::new(0);
        let mut pcm = RuntimeBytes::new(0);
        let data = input.snapshot.document().data();
        let mut raw_nodes = data.master.effects.nodes.len();
        let mut raw_edges = sum(
            data.master.effects.edges.len(),
            data.master.effects.nodes.len(),
            "master effect edges",
        )?;
        for binding in input.iter() {
            let binding = binding?;
            let policy_for_grant = stealing_policy(binding.instance, VoiceOwnership::Exclusive)?;
            if policy_for_grant.fade() > stealing.fade() {
                stealing = policy_for_grant;
            }
            count = sum(count, 1, "instrument groups")?;
            voices = voices
                .checked_add(binding.instance.performance.max_voices.as_u32())
                .ok_or(Fault::Overflow("project voices"))?;
            let graph = NativeGraphArrayStorageQuote::for_binding(
                input.snapshot,
                &binding,
                policy,
                VoiceOwnership::Exclusive,
            )?;
            let g = graph.ir_quote().shape();
            shape.nodes =
                IrStorageEntries::new(sum(shape.nodes.get(), g.nodes.get(), "project IR nodes")?);
            shape.edges =
                IrStorageEntries::new(sum(shape.edges.get(), g.edges.get(), "project IR edges")?);
            shape.tunings =
                IrStorageEntries::new(sum(shape.tunings.get(), 1, "project IR tunings")?);
            shape.samples = IrStorageEntries::new(sum(
                shape.samples.get(),
                g.samples.get(),
                "project IR samples",
            )?);
            shape.maps =
                IrStorageEntries::new(sum(shape.maps.get(), g.maps.get(), "project IR maps")?);
            shape.modulations = IrStorageEntries::new(sum(
                shape.modulations.get(),
                g.modulations.get(),
                "project IR modulations",
            )?);
            shape.scripts = IrStorageEntries::new(sum(
                shape.scripts.get(),
                g.scripts.get(),
                "project IR scripts",
            )?);
            shape.declared_programs = IrStorageEntries::new(sum(
                shape.declared_programs.get(),
                g.declared_programs.get(),
                "project IR declared programs",
            )?);
            let b = BindingTableQuote::for_binding(input.snapshot, &binding, limits, policy)?;
            authored = sum(authored, b.authored.get(), "project authored bindings")?;
            derived = sum(derived, b.derived.get(), "project derived bindings")?;
            dispositions = sum(
                dispositions,
                graph.disposition_entries().get(),
                "project dispositions",
            )?;
            construction = add(construction, graph.construction_backing_bound())?;
            let bank = sampler_core_bridge::SamplerProgramStorageQuote::for_nodes(
                input.snapshot,
                &binding.instance.patch.graph.nodes,
                limits.pcm_profile,
            )?;
            construction = add(
                construction,
                RuntimeBytes::new(bank.construction_backing_bound().get()),
            )?;
            pcm = add(pcm, RuntimeBytes::new(bank.pcm_backing_bound().get()))?;
            raw_nodes = sum(
                raw_nodes,
                sum(
                    binding.instance.patch.graph.nodes.len(),
                    binding.instance.channel.inserts.nodes.len(),
                    "instrument authored nodes",
                )?,
                "project authored nodes",
            )?;
            raw_edges = sum(
                raw_edges,
                sum(
                    binding.instance.patch.graph.edges.len(),
                    sum(
                        binding.instance.channel.inserts.edges.len(),
                        binding.instance.channel.inserts.nodes.len(),
                        "channel effect edges",
                    )?,
                    "instrument authored edges",
                )?,
                "project authored edges",
            )?;
            raw_edges = sum(
                raw_edges,
                effects::detector_edge_count(binding.instance),
                "project sidechain edges",
            )?;
            let track_sends = binding.track.sends.len();
            if track_sends > 0 {
                shape.nodes =
                    IrStorageEntries::new(sum(shape.nodes.get(), track_sends, "track send nodes")?);
                shape.edges = IrStorageEntries::new(sum(
                    shape.edges.get(),
                    sum(track_sends, track_sends, "track send edges")?,
                    "track send edges",
                )?);
                derived = sum(derived, track_sends, "track send derived bindings")?;
            }
            for node in &binding.instance.patch.graph.nodes {
                if let NodeDefinition::Sampler(sampler) = &node.definition {
                    let zones = data
                        .sampling
                        .maps()
                        .iter()
                        .find(|m| m.id() == sampler.map)
                        .map_or(0, |m| m.zones().len());
                    zone_entries = sum(zone_entries, zones, "project sample zones")?;
                    max_zones = max_zones.max(zones);
                }
            }
        }
        let return_count = data.returns.len();
        if return_count > usize::from(u16::MAX) + 1 {
            return Err(Fault::Overflow("project return bus grouping key"));
        }
        let return_limiter = usize::from(policy == MixPolicy::V1Saturation);
        for bus in &data.returns {
            let bus_effects = bus.effect_order.len();
            let bus_sends = bus.sends.len();
            shape.nodes = IrStorageEntries::new(sum(
                shape.nodes.get(),
                sum(
                    sum(bus_effects, 2 + return_limiter, "return bus nodes")?,
                    bus_sends,
                    "return bus send nodes",
                )?,
                "return bus nodes",
            )?);
            shape.edges = IrStorageEntries::new(sum(
                shape.edges.get(),
                sum(
                    sum(bus_effects, 2 + return_limiter, "return bus edges")?,
                    sum(bus_sends, bus_sends, "return bus send edges")?,
                    "return bus edges",
                )?,
                "return bus edges",
            )?);
            authored = sum(authored, bus_effects, "return bus authored bindings")?;
            derived = sum(
                derived,
                sum(2 + return_limiter, bus_sends, "return bus derived bindings")?,
                "return bus derived bindings",
            )?;
            dispositions = sum(dispositions, bus_effects, "return bus dispositions")?;
            raw_nodes = sum(raw_nodes, bus.effects.nodes.len(), "return bus raw nodes")?;
            raw_edges = sum(
                raw_edges,
                sum(
                    bus.effects.edges.len(),
                    bus.effects.nodes.len(),
                    "return bus raw edges",
                )?,
                "return bus raw edges",
            )?;
            construction = add(
                construction,
                effects::EffectStorageQuote::for_entries(entries(bus_effects))?.backing,
            )?;
            construction = add(
                construction,
                amount::<effects::PreparedChain>(1, "prepared return bus effects")?,
            )?;
        }
        let output_count = sum(count, return_count, "project mix outputs")?;
        let mg = mod_grids::quote(input.snapshot)?;
        raw_nodes = sum(raw_nodes, mg.nodes, "mod grid raw nodes")?;
        derived = sum(
            derived,
            sum(mg.signals, mg.lfos, "mod grid derived bindings")?,
            "mod grid derived bindings",
        )?;
        raw_edges = sum(
            raw_edges,
            sum(mg.edges, mg.modulations, "mod grid raw edges")?,
            "mod grid raw edges",
        )?;
        let node_count = NodeCount::measured(
            u32::try_from(raw_nodes).map_err(|_| Fault::Overflow("project authored nodes"))?,
        );
        if node_count > limits.graph_nodes {
            return Err(Fault::Graph {
                required: node_count,
                limit: limits.graph_nodes,
            });
        }
        let edge_count = EdgeCount::measured(
            u32::try_from(raw_edges).map_err(|_| Fault::Overflow("project authored edges"))?,
        );
        if edge_count > limits.graph_edges {
            return Err(Fault::GraphEdges {
                required: edge_count,
                limit: limits.graph_edges,
            });
        }
        shape.nodes = IrStorageEntries::new(sum(shape.nodes.get(), 1, "master sum node")?);
        shape.edges = IrStorageEntries::new(sum(
            shape.edges.get(),
            sum(count, 1, "master sum cables")?,
            "master sum cables",
        )?);
        if count == 0 {
            let effects = data.master.effect_order.len();
            let limiter = usize::from(policy == MixPolicy::V1Saturation);
            shape.nodes = IrStorageEntries::new(sum(
                shape.nodes.get(),
                sum(effects, 3 + limiter, "empty master nodes")?,
                "empty master nodes",
            )?);
            shape.edges = IrStorageEntries::new(sum(
                shape.edges.get(),
                sum(effects, 2 + limiter, "empty master edges")?,
                "empty master edges",
            )?);
            authored = sum(authored, effects, "empty master authored bindings")?;
            derived = sum(derived, 3 + limiter, "empty master derived bindings")?;
            dispositions = sum(
                dispositions,
                sum(effects, 2, "empty master dispositions")?,
                "empty master dispositions",
            )?;
            construction = add(
                construction,
                effects::EffectStorageQuote::for_entries(entries(effects))?.backing,
            )?;
            construction = add(
                construction,
                amount::<effects::PreparedChain>(1, "empty prepared master effects")?,
            )?;
        }
        if mg.nodes > 0 || mg.edges > 0 || mg.modulations > 0 {
            shape.nodes = IrStorageEntries::new(sum(
                shape.nodes.get(),
                sum(mg.nodes, mg.watched.nodes, "project mod grid nodes")?,
                "project mod grid nodes",
            )?);
            shape.edges = IrStorageEntries::new(sum(
                shape.edges.get(),
                sum(mg.edges, mg.watched.edges, "project mod grid edges")?,
                "project mod grid edges",
            )?);
            shape.modulations = IrStorageEntries::new(sum(
                shape.modulations.get(),
                mg.modulations,
                "project mod grid modulations",
            )?);
            construction = add(construction, mg.scratch_bytes)?;
        }
        // Physical address domains must fit before any merged or part owner is built.
        if count > usize::from(u16::MAX) + 1 {
            return Err(Fault::Overflow("project channel grouping key"));
        }
        for (value, field) in [
            (shape.nodes.get(), "project Core node address"),
            (shape.samples.get(), "project sample index"),
            (shape.maps.get(), "project sampler map address"),
        ] {
            let _address = u32::try_from(value).map_err(|_| Fault::Overflow(field))?;
        }
        let ir = IrStorageQuote::for_shape(shape)?;
        let core_shape = NativeCompilationStorageShape::new(
            shape,
            // Core renders a note-free graph once without creating an identity.
            VoiceCount::measured(voices.max(1)),
            PreparationEntries::new(1),
            PreparationEntries::new(0),
            NativeSamplerStorageShape::new(
                PreparationEntries::new(shape.maps.get()),
                SamplerZoneCount::measured(
                    u32::try_from(max_zones)
                        .map_err(|_| Fault::Overflow("project Core zone count"))?,
                ),
            ),
        )
        .with_voice_group_grants(PreparationEntries::new(count));
        let core = if shape.scripts.get() > 0 {
            NativeCompilationStorageQuote::for_script_shape(core_shape)?
        } else {
            NativeCompilationStorageQuote::for_shape(core_shape)?
        };
        let mut retained = RuntimeBytes::new(ir.retained_backing_bound().get());
        for term in [
            amount::<ProjectGraphIr>(1, "project IR owner header")?,
            NativeBindings::<NodeId, CoreNode>::required_heap(BindingEntries::new(authored))?,
            NativeBindings::<DerivedNodeIdentity, CoreNode>::required_heap(BindingEntries::new(
                derived,
            ))?,
            NativeBindings::<InstrumentId, CoreNode>::required_heap(BindingEntries::new(count))?,
            amount::<Disposition>(dispositions, "project dispositions")?,
            amount::<CoreNode>(output_count, "project channel outputs")?,
            amount::<NativeModulationIdentity>(
                shape.modulations.get(),
                "project modulation identities",
            )?,
            amount::<perty_engine::sample::SampleZone>(zone_entries, "relocated sample zones")?,
            amount::<perty_engine::sample::PreparedSample>(
                shape.samples.get(),
                "project PCM references",
            )?,
            amount::<perty_engine::ir::VoiceGroup>(count, "project voice groups")?,
            amount::<perty_engine::ir::VoiceGroupGrant>(count, "project voice grants")?,
            amount::<NoteProducerDeclaration>(1, "project compiled producer")?,
            amount::<perty_engine::ir::IrNode>(shape.nodes.get(), "project lowered nodes")?,
            amount::<perty_engine::ir::IrEdge>(shape.edges.get(), "project lowered edges")?,
            amount::<LoweredModulation>(shape.modulations.get(), "project lowered modulations")?,
        ] {
            retained = add(retained, term)?;
        }
        construction = add(construction, retained)?;
        construction = add(
            construction,
            add(
                amount::<GraphIrProduct>(1, "uncompiled instrument owner header")?,
                add(
                    NativeBindings::<InstrumentId, NoteSlot>::required_heap(BindingEntries::new(
                        count,
                    ))?,
                    amount::<GraphProduct<NativeBindings<InstrumentId, NoteSlot>>>(
                        1,
                        "compiled project owner header",
                    )?,
                )?,
            )?,
        )?;
        construction = add(
            construction,
            RuntimeBytes::new(ir.construction_backing_bound().get()),
        )?;
        // Node and sample relocation tables are temporary and may coexist with a part.
        construction = add(
            construction,
            NativeBindings::<CoreNode, CoreNode>::required_heap(BindingEntries::new(
                shape.nodes.get(),
            ))?,
        )?;
        construction = add(
            construction,
            NativeBindings::<SampleRef, SampleRef>::required_heap(BindingEntries::new(
                shape.samples.get(),
            ))?,
        )?;
        construction = add(
            construction,
            NativeBindings::<BusId, CoreNode>::required_heap(BindingEntries::new(return_count))?,
        )?;
        construction = add(
            construction,
            amount::<NativeBindings<BusId, CoreNode>>(1, "return bus sum table owner")?,
        )?;
        for _ in 0..4 {
            construction = add(construction, pcm)?;
        }
        // Only one part's bank is live at a time. Its captured snapshot is a
        // full independent logical view even though cloning it allocates nothing.
        construction = add(
            construction,
            RuntimeBytes::new(input.snapshot.retained_storage_bytes()?.as_u64()),
        )?;
        for term in [
            amount::<SamplerResourceBank>(1, "temporary sampler bank owner")?,
            amount::<perty_engine::ir::GraphIrBuilder>(1, "merged IR builder owner")?,
            amount::<NativeBindings<CoreNode, CoreNode>>(1, "node relocation owner")?,
            amount::<NativeBindings<SampleRef, SampleRef>>(1, "sample relocation owner")?,
            amount::<Vec<VoiceGroup>>(1, "voice group array owner")?,
            amount::<Vec<VoiceGroupGrant>>(1, "voice grant array owner")?,
            amount::<Vec<CoreNode>>(1, "channel output array owner")?,
            amount::<Vec<perty_engine::sample::PreparedSample>>(1, "PCM cache owner")?,
            amount::<Vec<NativeModulationIdentity>>(1, "modulation identity array owner")?,
            amount::<Vec<NoteProducerDeclaration>>(1, "producer array owner")?,
        ] {
            construction = add(construction, term)?;
        }
        // This quote prices Core as well; raw-IR assembly does not run it.
        construction = add(
            construction,
            RuntimeBytes::new(core.construction_backing_bound().get()),
        )?;
        retained = add(
            retained,
            RuntimeBytes::new(core.retained_backing_bound().get()),
        )?;
        retained = add(retained, pcm)?;
        Ok(Self {
            shape,
            core,
            groups: entries(count),
            outputs: entries(output_count),
            returns: BindingEntries::new(return_count),
            stealing,
            authored: BindingEntries::new(authored),
            derived: BindingEntries::new(derived),
            dispositions: entries(dispositions),
            modulation_records: entries(shape.modulations.get()),
            construction,
            retained,
            pcm,
            voices: VoiceCount::measured(voices),
            mod_grids: mg,
        })
    }
}
