//! Visit every DSP patch graph, effect chain, node and script.
use super::*;
use crate::graph::{DspGraphRole, EffectChain, GraphNode};
use crate::identity::NodeId;

/// An immutable DSP container together with its authored role: either a patch
/// graph (with cables and output) or an ordered effect chain.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub enum DspContainer<'a> {
    Patch(&'a GraphDefinition),
    Chain(&'a EffectChain, DspGraphRole),
}

impl<'a> DspContainer<'a> {
    pub const fn id(self) -> GraphId {
        match self {
            Self::Patch(graph) => graph.id,
            Self::Chain(chain, _) => chain.id,
        }
    }
    pub const fn role(self) -> DspGraphRole {
        match self {
            Self::Patch(_) => DspGraphRole::Patch,
            Self::Chain(_, role) => role,
        }
    }
    pub const fn as_graph(self) -> Option<&'a GraphDefinition> {
        match self {
            Self::Patch(graph) => Some(graph),
            Self::Chain(_, _) => None,
        }
    }
    pub const fn as_chain(self) -> Option<&'a EffectChain> {
        match self {
            Self::Patch(_) => None,
            Self::Chain(chain, _) => Some(chain),
        }
    }
    #[must_use]
    pub fn node(self, id: NodeId) -> Option<&'a GraphNode> {
        match self {
            Self::Patch(graph) => graph.node(id),
            Self::Chain(chain, _) => chain.node(id),
        }
    }
    #[must_use]
    pub fn script(self, id: NodeId) -> Option<&'a crate::scripts::ScriptDefinition> {
        match self {
            Self::Patch(graph) => graph.script(id),
            Self::Chain(chain, _) => chain.script(id),
        }
    }
    #[must_use]
    pub fn has_node(self, id: NodeId) -> bool {
        self.node(id).is_some()
    }
    #[must_use]
    pub fn module_of_script(self, id: NodeId) -> Option<NodeId> {
        match self {
            Self::Patch(graph) => graph.module_of_script(id),
            Self::Chain(chain, _) => chain.module_of_script(id),
        }
    }
    pub fn nodes(self) -> impl Iterator<Item = &'a GraphNode> {
        let (patch, chain) = match self {
            Self::Patch(graph) => (Some(graph.nodes.iter()), None),
            Self::Chain(chain, _) => (None, Some(chain.nodes())),
        };
        patch
            .into_iter()
            .flatten()
            .chain(chain.into_iter().flatten())
    }
}

impl ProjectCandidate {
    /// All patch graphs (`GraphDefinition`) in the document.
    pub fn dsp_patch_graphs(&self) -> impl Iterator<Item = &GraphDefinition> {
        self.instruments
            .iter()
            .map(|instance| &instance.patch.graph)
    }
    pub(crate) fn dsp_patch_graphs_mut(&mut self) -> impl Iterator<Item = &mut GraphDefinition> {
        self.instruments
            .iter_mut()
            .map(|instance| &mut instance.patch.graph)
    }
    /// All effect chains (`EffectChain`) across channels, master and returns.
    pub fn dsp_effect_chains(&self) -> impl Iterator<Item = (&EffectChain, DspGraphRole)> {
        self.instruments
            .iter()
            .map(|instance| (&instance.channel.inserts, DspGraphRole::Channel))
            .chain(std::iter::once((
                &self.master.effects,
                DspGraphRole::Master,
            )))
            .chain(
                self.returns
                    .iter()
                    .map(|bus| (&bus.effects, DspGraphRole::Return)),
            )
    }
    pub(crate) fn dsp_effect_chains_mut(&mut self) -> impl Iterator<Item = &mut EffectChain> {
        self.instruments
            .iter_mut()
            .map(|instance| &mut instance.channel.inserts)
            .chain(std::iter::once(&mut self.master.effects))
            .chain(self.returns.iter_mut().map(|bus| &mut bus.effects))
    }
    /// Every DSP patch graph and effect chain with its authored role.
    pub fn dsp_containers(&self) -> impl Iterator<Item = DspContainer<'_>> {
        self.dsp_patch_graphs().map(DspContainer::Patch).chain(
            self.dsp_effect_chains()
                .map(|(chain, role)| DspContainer::Chain(chain, role)),
        )
    }
    pub(crate) fn parameter_module_mut(
        &mut self,
        id: NodeId,
    ) -> Option<&mut crate::graph::NodeDefinition> {
        if let Some(grid) = self
            .mod_grids
            .iter()
            .position(|g| g.module_definitions().any(|(owner, _)| owner == id))
        {
            return self
                .mod_grids
                .get_mut(grid)?
                .module_definitions_mut()
                .find_map(|(owner, def)| (owner == id).then_some(def));
        }
        self.dsp_nodes_mut()
            .find(|n| n.id == id)
            .map(|n| &mut n.definition)
    }
    /// Current DSP graphs and effect chains share canonicalization and Script-floor traversal.
    /// Note Grid Script follows its separate stateless occurrence law.
    pub fn dsp_nodes(&self) -> impl Iterator<Item = &GraphNode> {
        self.dsp_patch_graphs()
            .flat_map(|graph| graph.nodes.iter())
            .chain(
                self.dsp_effect_chains()
                    .flat_map(|(chain, _)| chain.nodes()),
            )
    }
    pub(crate) fn dsp_nodes_mut(&mut self) -> impl Iterator<Item = &mut GraphNode> {
        let patch_nodes = self.instruments.iter_mut().flat_map(|instance| {
            instance
                .patch
                .graph
                .nodes
                .iter_mut()
                .chain(instance.channel.inserts.nodes_mut())
        });
        patch_nodes.chain(self.master.effects.nodes_mut()).chain(
            self.returns
                .iter_mut()
                .flat_map(|bus| bus.effects.nodes_mut()),
        )
    }
    pub(crate) fn for_each_script<E>(
        &self,
        visit: &mut impl FnMut(NodeId, &crate::scripts::ScriptDefinition) -> Result<(), E>,
    ) -> Result<(), E> {
        for node in self.dsp_nodes() {
            node.definition.for_each_script(node.id, visit)?;
        }
        for grid in &self.mod_grids {
            for (node, definition) in grid.module_definitions() {
                definition.for_each_script(node, visit)?;
            }
        }
        Ok(())
    }
    pub(crate) fn for_each_script_mut<E>(
        &mut self,
        visit: &mut impl FnMut(NodeId, &mut crate::scripts::ScriptDefinition) -> Result<(), E>,
    ) -> Result<(), E> {
        for node in self.dsp_nodes_mut() {
            node.definition.for_each_script_mut(node.id, visit)?;
        }
        for grid in &mut self.mod_grids {
            grid.for_each_script_mut(visit)?;
        }
        Ok(())
    }
}
