//! A compiled project and its storage quotes.
use super::*;

/// Readonly retained binding-table layout for the selected actual instrument.
/// This is neither the complete NativeProgram quote nor a storage reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct BindingTableQuote {
    pub(super) authored: BindingEntries,
    pub(super) derived: BindingEntries,
}

impl BindingTableQuote {
    pub(super) fn for_binding<'a>(
        snapshot: &ProjectSnapshot,
        route: impl Into<GraphRoute<'a>>,
        limits: &NativeLimits,
        policy: MixPolicy,
    ) -> Result<Self> {
        let route = route.into();
        let instance = route.instance();
        let _validated_edges = effects::source_budget(snapshot, instance, limits)?;
        let stage8 = scripts::counts(&instance.patch.graph)?;
        let authored = instance
            .patch
            .graph
            .nodes
            .len()
            .checked_add(stage8.hosted_scripts)
            .and_then(|n| n.checked_add(instance.channel.inserts.nodes.len()))
            .and_then(|n| n.checked_add(snapshot.document().data().master.effects.nodes.len()))
            .ok_or(Fault::BindingLayout)?;
        let derived = route
            .stages(policy)
            .count()
            .checked_add(stage8.macro_nodes)
            .ok_or(Fault::BindingLayout)?;
        let quote = Self {
            authored: BindingEntries::new(authored),
            derived: BindingEntries::new(derived),
        };
        let _validated_bytes = quote.heap_bytes()?;
        Ok(quote)
    }
    pub const fn authored_entries(self) -> BindingEntries {
        self.authored
    }
    pub const fn derived_entries(self) -> BindingEntries {
        self.derived
    }
    pub fn heap_bytes(self) -> Result<perty_project::authoring::recording::RuntimeBytes> {
        let authored = NativeBindings::<NodeId, CoreNode>::required_heap(self.authored)?.as_u64();
        let derived =
            NativeBindings::<DerivedNodeIdentity, CoreNode>::required_heap(self.derived)?.as_u64();
        Ok(perty_project::authoring::recording::RuntimeBytes::new(
            authored.checked_add(derived).ok_or(Fault::BindingLayout)?,
        ))
    }
}

#[derive(Debug)]
pub struct NativeProgram {
    pub(super) snapshot: ProjectSnapshot,
    pub(super) plan: std::sync::Arc<CompiledPlan>,
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    #[allow(dead_code)]
    pub(super) target: Option<NoteSlot>,
    pub(super) notes: AdmittedProjectedNotes<NativeIntent>,
    pub(super) contexts: Vec<PlacementSourceContext>,
    pub(super) authored: NativeBindings<NodeId, CoreNode>,
    pub(super) derived: NativeBindings<DerivedNodeIdentity, CoreNode>,
    pub(super) lowered_nodes: Vec<IrNode>,
    pub(super) lowered_edges: Vec<perty_engine::ir::IrEdge>,
    pub(super) modulations: Vec<LoweredModulation>,
    pub(super) dispositions: Vec<Disposition>,
}

impl NativeProgram {
    /// Core backing only, priced from the captured snapshot before constructing an IR.
    pub fn core_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
        policy: MixPolicy,
    ) -> Result<NativeCoreStorageQuote> {
        match compiler_bindings(snapshot, requests, &limits)? {
            CompilerBindings::Single(binding) => {
                let graph = NativeGraphArrayStorageQuote::for_binding(
                    snapshot,
                    &binding,
                    policy,
                    VoiceOwnership::Exclusive,
                )?;
                NativeCoreStorageQuote::for_binding(
                    snapshot,
                    &binding,
                    graph,
                    VoiceOwnership::Exclusive,
                )
            }
            CompilerBindings::Project(input) => Ok(NativeCoreStorageQuote::from_project(
                project_graph::ProjectGraphQuote::for_compiler(
                    input,
                    &limits,
                    policy,
                    VoiceOwnership::Exclusive,
                )?
                .core,
            )),
        }
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub fn mixed_core_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
        policy: MixPolicy,
        split: MixedVoiceSplit,
    ) -> Result<NativeCoreStorageQuote> {
        let binding = binding(snapshot, requests, &limits)?;
        let graph = NativeGraphArrayStorageQuote::for_binding(
            snapshot,
            &binding,
            policy,
            VoiceOwnership::Mixed(split),
        )?;
        NativeCoreStorageQuote::for_binding(snapshot, &binding, graph, VoiceOwnership::Mixed(split))
    }
    pub fn binding_table_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
        policy: MixPolicy,
    ) -> Result<BindingTableQuote> {
        match compiler_bindings(snapshot, requests, &limits)? {
            CompilerBindings::Single(binding) => {
                BindingTableQuote::for_binding(snapshot, &binding, &limits, policy)
            }
            CompilerBindings::Project(input) => {
                let quote = project_graph::ProjectGraphQuote::for_compiler(
                    input,
                    &limits,
                    policy,
                    VoiceOwnership::Exclusive,
                )?;
                Ok(BindingTableQuote {
                    authored: quote.authored,
                    derived: quote.derived,
                })
            }
        }
    }
    #[allow(dead_code)]
    pub fn timing_site_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
    ) -> Result<TimingSiteStorageQuote> {
        let _bindings = compiler_bindings(snapshot, requests, &limits)?;
        TimingSiteStorageQuote::for_requests(snapshot, requests, &limits)
    }
    /// Single-instrument component arrays; use NativeProgramStorageQuote for a whole compiler input.
    pub fn graph_array_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
        policy: MixPolicy,
    ) -> Result<NativeGraphArrayStorageQuote> {
        let binding = binding(snapshot, requests, &limits)?;
        NativeGraphArrayStorageQuote::for_binding(
            snapshot,
            &binding,
            policy,
            VoiceOwnership::Exclusive,
        )
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub fn mixed_graph_array_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
        policy: MixPolicy,
        split: MixedVoiceSplit,
    ) -> Result<NativeGraphArrayStorageQuote> {
        let binding = binding(snapshot, requests, &limits)?;
        NativeGraphArrayStorageQuote::for_binding(
            snapshot,
            &binding,
            policy,
            VoiceOwnership::Mixed(split),
        )
    }
    /// Single-instrument auxiliary component; the managed program quote covers all instruments.
    pub fn graph_auxiliary_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
    ) -> Result<GraphAuxiliaryStorageQuote> {
        let binding = binding(snapshot, requests, &limits)?;
        GraphAuxiliaryStorageQuote::for_binding(snapshot, &binding)
    }
    pub fn source_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
    ) -> Result<SourceAssemblyStorageQuote> {
        let bindings = compiler_bindings(snapshot, requests, &limits)?;
        let timing = TimingSiteStorageQuote::for_requests(snapshot, requests, &limits)?;
        match bindings {
            CompilerBindings::Single(binding) => SourceAssemblyStorageQuote::for_binding(
                snapshot,
                &binding,
                requests,
                &limits,
                timing,
                VoiceOwnership::Exclusive,
            ),
            CompilerBindings::Project(input) => {
                // Graph dispositions are independent of the output limiting policy.
                let graph = project_graph::ProjectGraphQuote::for_compiler(
                    input,
                    &limits,
                    MixPolicy::FloatHeadroom,
                    VoiceOwnership::Exclusive,
                )?;
                SourceAssemblyStorageQuote::for_project(snapshot, requests, &limits, timing, graph)
            }
        }
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    pub fn mixed_source_storage_quote(
        snapshot: &ProjectSnapshot,
        requests: &[PlacementSourceRequest],
        limits: NativeLimits,
        split: MixedVoiceSplit,
    ) -> Result<SourceAssemblyStorageQuote> {
        let binding = binding(snapshot, requests, &limits)?;
        let timing = TimingSiteStorageQuote::for_requests(snapshot, requests, &limits)?;
        SourceAssemblyStorageQuote::for_binding(
            snapshot,
            &binding,
            requests,
            &limits,
            timing,
            VoiceOwnership::Mixed(split),
        )
    }
    /// Only the assembly arrays and bounded downstream owners, excluding nested source and graph state.
    pub fn source_retained_backing_bytes(
        &self,
    ) -> Result<perty_project::authoring::recording::RuntimeBytes> {
        let entries = SourceStorageEntries::new;
        let mut bytes = source_storage::add(
            source_storage::bytes::<PlacementSourceContext>(
                entries(self.contexts.capacity()),
                "contexts",
            )?,
            source_storage::bytes::<Disposition>(
                entries(self.dispositions.capacity()),
                "dispositions",
            )?,
        )?;
        for backing in [
            self.notes
                .projection()
                .tempo_map()
                .storage_backing_bytes()
                .map_err(source_storage::SourceStorageError::from)?
                .get(),
            self.notes
                .projection()
                .disposition_backing_bytes()
                .map_err(source_storage::SourceStorageError::from)?
                .get(),
            self.notes
                .additional_backing_bytes()
                .map_err(source_storage::SourceStorageError::from)?
                .get(),
        ] {
            bytes = source_storage::add(
                bytes,
                perty_project::authoring::recording::RuntimeBytes::new(backing),
            )?;
        }
        Ok(bytes)
    }
    pub fn binding_heap_bytes(&self) -> Result<perty_project::authoring::recording::RuntimeBytes> {
        Ok(perty_project::authoring::recording::RuntimeBytes::new(
            self.authored
                .heap_bytes()?
                .as_u64()
                .checked_add(self.derived.heap_bytes()?.as_u64())
                .ok_or(Fault::BindingLayout)?,
        ))
    }
    pub const fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub fn lowered_edges(&self) -> &[perty_engine::ir::IrEdge] {
        &self.lowered_edges
    }
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }
    pub(crate) const fn shared_plan(&self) -> &std::sync::Arc<CompiledPlan> {
        &self.plan
    }
    #[cfg(all(test, feature = "mixed-source-rehearsal"))]
    /// A single-instrument note address only. A whole project deliberately has
    /// no implicit live instrument; this is not a live-source admission certificate.
    #[allow(dead_code)]
    pub const fn target(&self) -> Option<NoteSlot> {
        self.target
    }
    pub const fn notes(&self) -> &AdmittedProjectedNotes<NativeIntent> {
        &self.notes
    }
    pub fn contexts(&self) -> &[PlacementSourceContext] {
        &self.contexts
    }
    pub const fn authored(&self) -> &NativeBindings<NodeId, CoreNode> {
        &self.authored
    }
    pub const fn derived(&self) -> &NativeBindings<DerivedNodeIdentity, CoreNode> {
        &self.derived
    }
    pub fn dispositions(&self) -> &[Disposition] {
        &self.dispositions
    }
    pub fn modulations(&self) -> &[LoweredModulation] {
        &self.modulations
    }
    pub fn lowered_nodes(&self) -> &[IrNode] {
        &self.lowered_nodes
    }
}
