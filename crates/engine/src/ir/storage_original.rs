//! Frozen 3d56e121 builder/build; import/caller/private prepass representation adapters only.
use super::*;
impl GraphIrBuilder {
    /// Install an immutable script and its signal dependency edges.
    pub(super) fn script_original(
        mut self,
        program: crate::script::ScriptProgram,
        scope: ExecutionScope,
    ) -> Self {
        let reference = crate::script::ScriptRef::new(self.scripts.len());
        let id = program.node();
        let mut node = IrNode::new(
            id,
            match program.domain() {
                crate::script::ScriptDomain::Control => IrNodeKind::Script { program: reference },
                crate::script::ScriptDomain::Note => IrNodeKind::NoteScript { program: reference },
                crate::script::ScriptDomain::Audio(_) => {
                    IrNodeKind::AudioScript { program: reference }
                }
            },
            scope,
        );
        node.logical_identity = program
            .canonical_identity()
            .map(crate::script::CanonicalScriptIdentity::node);
        self.nodes.push(node);
        for (port, (source, source_port, domain, _)) in program.signals().enumerate() {
            self = self.connect_original(
                (source, source_port),
                (id, PortId::new(u16::try_from(port).unwrap_or(u16::MAX))),
                domain,
            );
        }
        self.scripts.push(program);
        self
    }

    /// Add a node.
    pub(super) fn node_original(
        mut self,
        id: NodeId,
        kind: IrNodeKind,
        scope: ExecutionScope,
    ) -> Self {
        self.nodes.push(IrNode::new(id, kind, scope));
        self
    }

    /// Install an authored node with its full identity, independently of its IR address.
    pub(super) fn logical_node_original(
        mut self,
        id: NodeId,
        identity: crate::logical::LogicalNodeIdentity,
        kind: IrNodeKind,
        scope: ExecutionScope,
    ) -> Self {
        let mut node = IrNode::new(id, kind, scope);
        node.logical_identity = Some(identity);
        self.nodes.push(node);
        self
    }

    /// Install a compiler-created stage with explicit full owner/role identity.
    /// This label does not qualify its kernel, scope, owner role or parameter law.
    pub(super) fn derived_node_original(
        mut self,
        id: NodeId,
        identity: crate::logical::DerivedNodeIdentity,
        kind: IrNodeKind,
        scope: ExecutionScope,
    ) -> Self {
        let mut node = IrNode::new(id, kind, scope);
        node.derived_identity = Some(identity);
        self.nodes.push(node);
        self
    }

    /// State the tuning one execution scope resolves its keys through.
    ///
    /// Declaring a second one for the same scope refuses at [`Self::build`] rather than
    /// overwriting: `SOUND-INV-021` requires one prepared value per scope, and silently
    /// keeping the last of two would decide by declaration order which scale a plan sounds
    /// in.
    pub(super) fn tuning_original(mut self, scope: ExecutionScope, tuning: PreparedTuning) -> Self {
        self.tunings.push(ScopeTuning::new(scope, tuning));
        self
    }

    /// Add a prepared sample. Its [`crate::sample::SampleRef`] is its position: the first
    /// sample added is `SampleRef::new(0)`, as an edge's id is its position in the order
    /// the edges were connected.
    pub(super) fn sample_original(mut self, sample: PreparedSample) -> Self {
        self.samples.push(sample);
        self
    }

    /// Add a sample map. Its [`SampleMapRef`] is its position, as a sample's is.
    pub(super) fn sample_map_original(mut self, map: SampleMap) -> Self {
        self.maps.push(map);
        self
    }

    /// Connect one node's output port to another's input port.
    pub(super) fn connect_original(
        mut self,
        from: (NodeId, PortId),
        to: (NodeId, PortId),
        domain: SignalDomain,
    ) -> Self {
        self.edges
            .push(IrEdge::new(EdgeId::new(self.next_edge), from, to, domain));
        self.next_edge = self.next_edge.saturating_add(1);
        self
    }

    /// Feed one node's control-domain output into another node's parameter at a depth
    /// (`SOUND-INV-027`). Its [`ModulationId`] is its position in the order the edges were
    /// connected, as an edge's is.
    pub(super) fn modulate_original(
        mut self,
        source: (NodeId, PortId),
        target: (NodeId, ParameterId),
        depth: ModulationDepth,
    ) -> Self {
        self.modulations.push(IrModulation {
            id: ModulationId::new(self.next_modulation),
            source: IrModulationSource::Signal {
                node: source.0,
                port: source.1,
                timing: ModulationTiming::CurrentQuantum,
            },
            target,
            depth,
        });
        self.next_modulation = self.next_modulation.saturating_add(1);
        self
    }

    /// Replace what the plan declares it needs.
    pub(super) fn declaring_original(mut self, declarations: PlanDeclarations) -> Self {
        self.declarations = declarations;
        self
    }

    /// Finish, or say why the plan cannot be read.
    ///
    /// Indexed rather than scanned: the obvious form compares every node against every
    /// earlier one and every edge against every node, which is quadratic in a plan the
    /// profile admits. Hashing here is free of consequence — nothing in this function
    /// runs on the audio thread — and the map is dropped before the IR is returned.
    pub(super) fn build_original(mut self) -> Result<GraphIr, IrError> {
        let voices = self
            .declarations
            .note_producers
            .iter()
            .fold(0u32, |count, producer| {
                count.saturating_add(producer.simultaneous_notes.get())
            })
            .max(1);
        for program in &self.scripts {
            let scope = self
                .nodes
                .iter()
                .find(|node| node.id() == program.node())
                .map_or(ExecutionScope::Global, |node| node.scope());
            let instances = if scope.is_voice() { voices } else { 1 };
            let rate = self
                .tunings
                .iter()
                .find(|entry| entry.scope() == scope)
                .map_or(crate::oversampling::InstrumentRate::Base, |entry| {
                    entry.rate
                });
            self.declarations
                .programs
                .retain(|declared| declared.id() != program.work().id());
            let instances = if program.domain() == crate::script::ScriptDomain::Note {
                self.declarations
                    .authored_sources
                    .iter()
                    .fold(0_u32, |total, source| {
                        total.saturating_add(source.destination_occupancy.get() / 2)
                    })
            } else {
                instances
            };
            self.declarations
                .programs
                .push(program.work_for(instances, rate));
        }
        let mut kinds: std::collections::HashMap<NodeId, IrNodeKind> =
            std::collections::HashMap::with_capacity(self.nodes.len());
        for node in &self.nodes {
            if kinds.insert(node.id(), node.kind()).is_some() {
                return Err(IrError::DuplicateNode { id: node.id() });
            }
        }
        let mut logical_scripts = std::collections::BTreeMap::new();
        for program in &self.scripts {
            if let Some(identity) = program.canonical_identity()
                && let Some(first) = logical_scripts.insert(identity.node(), program.node())
            {
                return Err(IrError::DuplicateLogicalScript {
                    identity: identity.node(),
                    first,
                    second: program.node(),
                });
            }
        }
        let mut derived_nodes = std::collections::BTreeMap::new();
        for node in &self.nodes {
            if let Some(identity) = node.derived_identity()
                && let Some(first) = derived_nodes.insert(identity, node.id())
            {
                return Err(IrError::DuplicateDerivedNode {
                    first,
                    second: node.id(),
                });
            }
        }
        let mut logical_nodes = std::collections::BTreeMap::new();
        for node in &self.nodes {
            if let Some(identity) = node.logical_identity()
                && let Some(first) = logical_nodes.insert(identity, node.id())
            {
                return Err(IrError::DuplicateLogicalNode {
                    identity,
                    first,
                    second: node.id(),
                });
            }
        }
        for node in &self.nodes {
            if let IrNodeKind::Script { program }
            | IrNodeKind::AudioScript { program }
            | IrNodeKind::NoteScript { program } = node.kind()
                && !self.scripts.get(program.index()).is_some_and(|program| {
                    program.node() == node.id()
                        && program
                            .canonical_identity()
                            .map(crate::script::CanonicalScriptIdentity::node)
                            == node.logical_identity()
                        && matches!(
                            (node.kind(), program.domain()),
                            (
                                IrNodeKind::Script { .. },
                                crate::script::ScriptDomain::Control
                            ) | (
                                IrNodeKind::AudioScript { .. },
                                crate::script::ScriptDomain::Audio(_)
                            ) | (
                                IrNodeKind::NoteScript { .. },
                                crate::script::ScriptDomain::Note
                            )
                        )
                })
            {
                return Err(IrError::ScriptResource { node: node.id() });
            }
        }
        for program in &self.scripts {
            for (input, span) in program.inputs.iter().zip(&program.spans) {
                if let crate::script::ProgramInput::External(
                    crate::script::ScriptSource::Signal { node, .. }
                    | crate::script::ScriptSource::AudioSignal { node, .. }
                    | crate::script::ScriptSource::Parameter { node, .. },
                ) = input
                    && !kinds.contains_key(node)
                {
                    return Err(IrError::ScriptBinding {
                        node: program.node(),
                        span: *span,
                        reason: crate::script::ScriptBindingFault::MissingNode {
                            source_node: *node,
                        },
                    });
                }
            }
        }
        for edge in &self.edges {
            let (source_id, _) = edge.from();
            let (target_id, _) = edge.to();
            let source = kinds.get(&source_id).ok_or(IrError::UnknownNode {
                edge: edge.id(),
                node: source_id,
            })?;
            if !kinds.contains_key(&target_id) {
                return Err(IrError::UnknownNode {
                    edge: edge.id(),
                    node: target_id,
                });
            }
            if !source.is_source() {
                return Err(IrError::NotASource {
                    edge: edge.id(),
                    node: source_id,
                });
            }
        }
        for modulation in &self.modulations {
            let source_id = modulation.source_node();
            let (target_id, _) = modulation.target();
            let source = kinds
                .get(&source_id)
                .ok_or(IrError::UnknownModulationNode {
                    modulation: modulation.id(),
                    node: source_id,
                })?;
            if !kinds.contains_key(&target_id) {
                return Err(IrError::UnknownModulationNode {
                    modulation: modulation.id(),
                    node: target_id,
                });
            }
            if !source.is_source() {
                return Err(IrError::ModulationNotFromASource {
                    modulation: modulation.id(),
                    node: source_id,
                });
            }
        }
        for (index, entry) in self.tunings.iter().enumerate() {
            if self.tunings[..index]
                .iter()
                .any(|earlier| earlier.scope() == entry.scope())
            {
                return Err(IrError::DuplicateScopeTuning {
                    scope: entry.scope(),
                });
            }
        }
        // ADR-0026: every zone names a sample the plan holds and plays a region inside it,
        // and every sampler names a map the plan holds. Checked here, where the tables
        // are, so a prepared record never carries a region the sample cannot serve.
        for (map_index, map) in self.maps.iter().enumerate() {
            let map_ref = SampleMapRef::new(u32::try_from(map_index).unwrap_or(u32::MAX));
            for (zone_index, zone) in map.zones().iter().enumerate() {
                let Some(sample) = self.samples.get(zone.sample().index()) else {
                    return Err(IrError::UnknownSample {
                        map: map_ref,
                        zone: zone_index,
                        sample: zone.sample(),
                    });
                };
                if zone.region().end() > sample.frame_count() {
                    return Err(IrError::RegionOutsideSample {
                        map: map_ref,
                        zone: zone_index,
                        end: zone.region().end(),
                        frames: sample.frame_count(),
                    });
                }
                if let Some(loop_region) = zone.loop_region()
                    && (loop_region.start() < zone.region().start()
                        || loop_region.end() > zone.region().end())
                {
                    return Err(IrError::LoopOutsideRegion {
                        map: map_ref,
                        zone: zone_index,
                        start: loop_region.start(),
                        end: loop_region.end(),
                        region_start: zone.region().start(),
                        region_end: zone.region().end(),
                    });
                }
            }
        }
        for node in &self.nodes {
            if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } =
                node.kind()
                && self.maps.get(map.index()).is_none()
            {
                return Err(IrError::UnknownSampleMap {
                    node: node.id(),
                    map,
                });
            }
        }
        let mut incoming: std::collections::HashMap<NodeId, Vec<NodeId>> =
            std::collections::HashMap::new();
        for edge in &self.edges {
            incoming.entry(edge.to().0).or_default().push(edge.from().0);
        }
        let mut pending: Vec<_> = self
            .modulations
            .iter()
            .rev()
            .filter(|edge| edge.runs_in_prepass())
            .map(|edge| (edge.source_node(), edge.id()))
            .collect();
        let mut prepass_nodes = std::collections::BTreeMap::new();
        while let Some((node, modulation)) = pending.pop() {
            if let std::collections::btree_map::Entry::Vacant(entry) = prepass_nodes.entry(node) {
                entry.insert(modulation);
                if let Some(sources) = incoming.get(&node) {
                    pending.extend(sources.iter().map(|source| (*source, modulation)));
                }
            }
        }
        let graph = GraphIr {
            resources: resources::Resources::default(),
            prepass_nodes: prepass_nodes.into_iter().collect(),
            nodes: self.nodes,
            edges: self.edges,
            declarations: self.declarations,
            tunings: self.tunings,
            samples: self.samples,
            maps: self.maps,
            modulations: self.modulations,
            scripts: self.scripts,
        };
        let shape = graph.resource_shape();
        graph.with_resource_analysis(shape).map_err(IrError::from)
    }
}
