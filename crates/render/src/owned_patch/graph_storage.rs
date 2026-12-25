//! Backing of temporary effect/route inputs; excludes IR, Core, sampler and source owners.
use super::*;
use perty_project::authoring::recording::RuntimeBytes;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct GraphAuxiliaryStorageQuote {
    channel: effects::EffectStorageQuote,
    master: effects::EffectStorageQuote,
    routes: modulation::RouteStorageQuote,
    audible: BindingEntries,
    construction: RuntimeBytes,
    prepared: RuntimeBytes,
}
impl GraphAuxiliaryStorageQuote {
    pub(super) fn for_binding<'a>(
        snapshot: &ProjectSnapshot,
        route: impl Into<GraphRoute<'a>>,
    ) -> Result<Self> {
        let route = route.into();
        let instance = route.instance();
        let channel = effects::EffectStorageQuote::for_entries(SourceStorageEntries::new(
            instance.channel.insert_order.len(),
        ))?;
        let master = effects::EffectStorageQuote::for_entries(SourceStorageEntries::new(
            snapshot.document().data().master.effect_order.len(),
        ))?;
        let audible = BindingEntries::new(instance.patch.graph.nodes.len());
        let routes = modulation::RouteStorageQuote::for_graph(&instance.patch.graph, audible)?;
        let effects = source_storage::add(channel.backing, master.backing)?;
        Ok(Self {
            channel,
            master,
            routes,
            audible,
            construction: source_storage::add(effects, routes.construction)?,
            prepared: source_storage::add(effects, routes.prepared)?,
        })
    }
    pub const fn channel_entries(self) -> SourceStorageEntries {
        self.channel.entries
    }
    pub const fn master_entries(self) -> SourceStorageEntries {
        self.master.entries
    }
    pub const fn route_entries(self) -> SourceStorageEntries {
        self.routes.entries
    }
    pub const fn audible_entries(self) -> BindingEntries {
        self.audible
    }
    pub const fn construction_backing_bound(self) -> RuntimeBytes {
        self.construction
    }
    /// Prepared temporary chains/routes; not final NativeProgram retention.
    pub const fn prepared_backing_bound(self) -> RuntimeBytes {
        self.prepared
    }
    pub(super) fn validate_active(self, active: &NativeSet<NodeId>) -> Result<()> {
        if active.storage_entries() != self.audible
            || active.heap_bytes()? != NativeBindings::<NodeId, ()>::required_heap(self.audible)?
        {
            return Err(Fault::BindingGranted {
                name: "graph auxiliary audible set",
                requested: self.audible,
                granted: active.storage_entries(),
            });
        }
        Ok(())
    }
}
