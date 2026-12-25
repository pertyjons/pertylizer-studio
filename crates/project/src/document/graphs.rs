//! Visit every DSP graph, node and script.
use super::*;

/// An immutable captured graph together with its authored role and processing order.
/// This is authoring metadata, not an execution-scope or rendering qualification.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct DspGraphCapture<'a> {
    pub(crate) graph: &'a GraphDefinition,
    pub(crate) role: crate::graph::DspGraphRole,
    pub(crate) order: Option<&'a [crate::identity::NodeId]>,
}
pub(crate) struct DspGraphCaptureMut<'a> {
    pub(crate) graph: &'a mut GraphDefinition,
    pub(crate) role: crate::graph::DspGraphRole,
    pub(crate) order: Option<&'a mut Vec<crate::identity::NodeId>>,
}
impl<'a> DspGraphCapture<'a> {
    pub const fn graph(self) -> &'a GraphDefinition {
        self.graph
    }
    pub const fn role(self) -> crate::graph::DspGraphRole {
        self.role
    }
    /// Present for channel, master and return effect chains, including empty chains.
    pub const fn processing_order(self) -> Option<&'a [crate::identity::NodeId]> {
        self.order
    }
}

impl ProjectCandidate {
    pub(super) fn dsp_graphs(&self) -> impl Iterator<Item = &GraphDefinition> {
        self.dsp_graph_captures().map(|capture| capture.graph)
    }
    pub fn dsp_graph_captures(&self) -> impl Iterator<Item = DspGraphCapture<'_>> {
        use crate::graph::DspGraphRole;
        self.instruments
            .iter()
            .flat_map(|instance| {
                [
                    DspGraphCapture {
                        graph: &instance.patch.graph,
                        role: DspGraphRole::Patch,
                        order: None,
                    },
                    DspGraphCapture {
                        graph: &instance.channel.inserts,
                        role: DspGraphRole::Channel,
                        order: Some(&instance.channel.insert_order),
                    },
                ]
            })
            .chain(std::iter::once(DspGraphCapture {
                graph: &self.master.effects,
                role: DspGraphRole::Master,
                order: Some(&self.master.effect_order),
            }))
            .chain(self.returns.iter().map(|bus| DspGraphCapture {
                graph: &bus.effects,
                role: DspGraphRole::Return,
                order: Some(&bus.effect_order),
            }))
    }
    pub(crate) fn parameter_module_mut(
        &mut self,
        id: crate::identity::NodeId,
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
    pub(crate) fn dsp_graphs_mut(&mut self) -> impl Iterator<Item = &mut GraphDefinition> {
        self.dsp_graph_captures_mut().map(|capture| capture.graph)
    }
    pub(crate) fn dsp_graph_captures_mut(
        &mut self,
    ) -> impl Iterator<Item = DspGraphCaptureMut<'_>> {
        use crate::graph::DspGraphRole;
        self.instruments
            .iter_mut()
            .flat_map(|instance| {
                [
                    DspGraphCaptureMut {
                        graph: &mut instance.patch.graph,
                        role: DspGraphRole::Patch,
                        order: None,
                    },
                    DspGraphCaptureMut {
                        graph: &mut instance.channel.inserts,
                        role: DspGraphRole::Channel,
                        order: Some(&mut instance.channel.insert_order),
                    },
                ]
            })
            .chain(std::iter::once(DspGraphCaptureMut {
                graph: &mut self.master.effects,
                role: DspGraphRole::Master,
                order: Some(&mut self.master.effect_order),
            }))
            .chain(self.returns.iter_mut().map(|bus| DspGraphCaptureMut {
                graph: &mut bus.effects,
                role: DspGraphRole::Return,
                order: Some(&mut bus.effect_order),
            }))
    }
    /// Current DSP graphs share canonicalization and Script-floor traversal.
    /// Note Grid Script follows its separate stateless occurrence law.
    pub fn dsp_nodes(&self) -> impl Iterator<Item = &crate::graph::GraphNode> {
        self.dsp_graphs().flat_map(|graph| graph.nodes.iter())
    }
    pub(crate) fn dsp_nodes_mut(&mut self) -> impl Iterator<Item = &mut crate::graph::GraphNode> {
        self.dsp_graphs_mut()
            .flat_map(|graph| graph.nodes.iter_mut())
    }
    pub(crate) fn for_each_script<E>(
        &self,
        visit: &mut impl FnMut(
            crate::identity::NodeId,
            &crate::scripts::ScriptDefinition,
        ) -> Result<(), E>,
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
        visit: &mut impl FnMut(
            crate::identity::NodeId,
            &mut crate::scripts::ScriptDefinition,
        ) -> Result<(), E>,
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
