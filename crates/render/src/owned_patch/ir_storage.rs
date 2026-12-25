//! Native graph arrays and fixed IR; Core, sampler-bank and nested input owners are separate.
use super::*;
use perty_engine::ir::{IrStorageEntries, IrStorageQuote, IrStorageShape};
use perty_project::authoring::recording::RuntimeBytes;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NativeGraphArrayStorageQuote {
    refs: SourceStorageEntries,
    nodes: SourceStorageEntries,
    edges: SourceStorageEntries,
    modulations: SourceStorageEntries,
    dispositions: SourceStorageEntries,
    producers: SourceStorageEntries,
    ir: IrStorageQuote,
    own: RuntimeBytes,
    construction: RuntimeBytes,
    returned: RuntimeBytes,
}
impl NativeGraphArrayStorageQuote {
    pub(super) fn for_binding<'a>(
        snapshot: &ProjectSnapshot,
        route: impl Into<GraphRoute<'a>>,
        policy: MixPolicy,
        ownership: VoiceOwnership,
    ) -> Result<Self> {
        let route = route.into();
        let data = snapshot.document().data();
        let instance = route.instance();
        let graph = &instance.patch.graph;
        let stage8 = scripts::counts(graph)?;
        let stages = route.stages(policy).count();
        let effect_nodes = instance
            .channel
            .inserts
            .nodes
            .len()
            .checked_add(data.master.effects.nodes.len())
            .ok_or(source_storage::SourceStorageError::Layout("effect nodes"))?;
        let nodes = graph
            .nodes
            .len()
            .checked_add(stage8.hosted_scripts)
            .and_then(|n| n.checked_add(stage8.macro_nodes))
            .and_then(|n| n.checked_add(stage8.fan_in_nodes))
            .and_then(|n| n.checked_add(effect_nodes))
            .and_then(|n| n.checked_add(stages))
            .ok_or(source_storage::SourceStorageError::Layout("IR nodes"))?;
        let edges = graph
            .edges
            .len()
            .checked_add(effects::detector_edge_count(instance))
            .and_then(|n| n.checked_add(stage8.script_edges))
            .and_then(|n| n.checked_add(stage8.fan_in_nodes))
            .and_then(|n| n.checked_add(effect_nodes))
            .and_then(|n| n.checked_add(stages))
            .ok_or(source_storage::SourceStorageError::Layout("IR edges"))?;
        let auxiliary = GraphAuxiliaryStorageQuote::for_binding(snapshot, route)?;
        let modulations = auxiliary.route_entries();
        let mut maps = 0usize;
        let mut samples = 0usize;
        for node in &graph.nodes {
            if let NodeDefinition::Sampler(sampler) = &node.definition {
                maps = maps
                    .checked_add(1)
                    .ok_or(source_storage::SourceStorageError::Layout("IR maps"))?;
                let zones = data
                    .sampling
                    .maps()
                    .iter()
                    .find(|map| map.id() == sampler.map)
                    .map_or(0, |map| map.zones().len());
                samples = samples
                    .checked_add(zones)
                    .ok_or(source_storage::SourceStorageError::Layout("IR samples"))?;
            }
        }
        let entries = IrStorageEntries::new;
        let ir = IrStorageQuote::for_shape(IrStorageShape {
            nodes: entries(nodes),
            edges: entries(edges),
            tunings: entries(1),
            samples: entries(samples),
            maps: entries(maps),
            modulations: entries(modulations.get()),
            scripts: entries(stage8.total_scripts()),
            declared_programs: entries(0),
        })?;
        let refs = SourceStorageEntries::new(graph.nodes.len());
        let nodes = SourceStorageEntries::new(nodes);
        let edges = SourceStorageEntries::new(edges);
        let dispositions = SourceStorageEntries::new(
            (2usize + usize::from(stealing_disposition(instance).is_some()))
                .checked_add(effect_nodes)
                .and_then(|n| n.checked_add(graph.nodes.len()))
                .ok_or(source_storage::SourceStorageError::Layout(
                    "graph dispositions",
                ))?,
        );
        let producers = SourceStorageEntries::new(
            ownership
                .producer_shape(route.voices(ownership)?)
                .ranges()
                .len(),
        );
        let mut returned = RuntimeBytes::new(0);
        for bytes in [
            source_storage::bytes::<IrNode>(nodes, "lowered nodes")?,
            source_storage::bytes::<perty_engine::ir::IrEdge>(edges, "lowered edges")?,
            source_storage::bytes::<LoweredModulation>(modulations, "lowered modulations")?,
            source_storage::bytes::<Disposition>(dispositions, "graph dispositions")?,
            BindingTableQuote {
                authored: BindingEntries::new(
                    graph
                        .nodes
                        .len()
                        .checked_add(stage8.hosted_scripts)
                        .and_then(|n| n.checked_add(effect_nodes))
                        .ok_or(Fault::BindingLayout)?,
                ),
                derived: BindingEntries::new(
                    stages
                        .checked_add(stage8.macro_nodes)
                        .ok_or(Fault::BindingLayout)?,
                ),
            }
            .heap_bytes()?,
        ] {
            returned = source_storage::add(returned, bytes)?;
        }
        let own = source_storage::add(
            source_storage::add(
                source_storage::bytes::<&perty_project::graph::GraphNode>(
                    refs,
                    "active node references",
                )?,
                source_storage::bytes::<NoteProducerDeclaration>(producers, "note producers")?,
            )?,
            returned,
        )?;
        let mut construction = source_storage::add(
            own,
            RuntimeBytes::new(ir.construction_backing_bound().get()),
        )?;
        construction = source_storage::add(construction, auxiliary.construction_backing_bound())?;
        // Original active set, simple kinds and final matrix set are separate from the audible copy.
        for term in [
            NativeBindings::<NodeId, ()>::required_heap(BindingEntries::new(graph.nodes.len()))?,
            NativeBindings::<NodeId, Option<IrNodeKind>>::required_heap(BindingEntries::new(
                graph.nodes.len(),
            ))?,
            NativeBindings::<NodeId, ()>::required_heap(BindingEntries::new(graph.nodes.len()))?,
        ] {
            construction = source_storage::add(construction, term)?;
        }
        Ok(Self {
            refs,
            nodes,
            edges,
            modulations,
            dispositions,
            producers,
            ir,
            own,
            construction,
            returned,
        })
    }
    pub const fn reference_entries(self) -> SourceStorageEntries {
        self.refs
    }
    pub const fn node_entries(self) -> SourceStorageEntries {
        self.nodes
    }
    pub const fn edge_entries(self) -> SourceStorageEntries {
        self.edges
    }
    pub const fn modulation_entries(self) -> SourceStorageEntries {
        self.modulations
    }
    pub const fn disposition_entries(self) -> SourceStorageEntries {
        self.dispositions
    }
    pub const fn producer_entries(self) -> SourceStorageEntries {
        self.producers
    }
    pub const fn ir_quote(self) -> IrStorageQuote {
        self.ir
    }
    pub const fn own_array_backing_bound(self) -> RuntimeBytes {
        self.own
    }
    pub const fn construction_backing_bound(self) -> RuntimeBytes {
        self.construction
    }
    /// Returned GraphProduct arrays/bindings, not its separately prepared Core plan.
    pub const fn returned_backing_bound(self) -> RuntimeBytes {
        self.returned
    }
}
pub(super) fn checked_ir(
    result: std::result::Result<GraphIr, perty_engine::ir::IrError>,
) -> Result<GraphIr> {
    match result {
        Err(perty_engine::ir::IrError::Storage(error)) => Err(Fault::IrStorage(error)),
        other => checked(other),
    }
}
#[cfg(test)]
pub(super) fn returned_backing(graph: &GraphProduct) -> Result<RuntimeBytes> {
    let count = SourceStorageEntries::new;
    let mut total = RuntimeBytes::new(0);
    for bytes in [
        source_storage::bytes::<IrNode>(count(graph.lowered_nodes.capacity()), "lowered nodes")?,
        source_storage::bytes::<perty_engine::ir::IrEdge>(
            count(graph.lowered_edges.capacity()),
            "lowered edges",
        )?,
        source_storage::bytes::<LoweredModulation>(
            count(graph.modulations.capacity()),
            "lowered modulations",
        )?,
        source_storage::bytes::<Disposition>(
            count(graph.dispositions.capacity()),
            "graph dispositions",
        )?,
        graph.authored.heap_bytes()?,
        graph.derived.heap_bytes()?,
    ] {
        total = source_storage::add(total, bytes)?;
    }
    Ok(total)
}
#[cfg(test)]
#[path = "../../../project/tests/support/owned_patch_ir_storage_tests.rs"]
mod tests;
