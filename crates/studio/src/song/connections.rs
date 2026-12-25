//! Checks direct voice cables before preview and commit.
use super::*;

use perty_project::authoring::parameter_fields::ParameterOwner;
use perty_project::{
    authoring::presentation::{self, PortDirection, PortPresentation},
    graph::{GraphEndpoint, NodeDefinition},
};
use perty_render::owned_patch::VoiceCables;
use std::collections::BTreeMap;

pub(crate) const VOICE_PORTS_REQUIRED: &str = "Choose ports in the current instrument voice patch";

const SCRIPT_PORTS_UNVERIFIED: &str =
    "Cannot connect. Studio cannot yet verify dynamic Script ports.";

pub(crate) struct ConnectionCase {
    pub cable: GraphConnection,
}

/// Shared by hover, release and keyboard selection. The editor keeps its
/// single-audio-input policy even though native graphs can contain sums.
pub(crate) struct Connections<'a> {
    graph: &'a GraphDefinition,
    native: VoiceCables<'a>,
    ports: BTreeMap<NodeId, &'static [PortPresentation]>,
}

impl<'a> Connections<'a> {
    pub fn new(graph: &'a GraphDefinition) -> Result<Self, &'static str> {
        let mut ports = BTreeMap::new();
        for node in &graph.nodes {
            let variant = ParameterOwner::Native(&node.definition)
                .variant()
                .map_err(|_| "Cannot read module ports")?;
            ports.insert(node.id, presentation::ports(&variant));
        }
        Ok(Self {
            graph,
            native: VoiceCables::new(graph),
            ports,
        })
    }

    pub fn choices(&self) -> Result<Vec<GraphConnection>, Error> {
        let mut outputs = Vec::new();
        let mut inputs = Vec::new();
        for (&node, ports) in &self.ports {
            for port in *ports {
                let endpoint = GraphEndpoint {
                    node,
                    port: port.key.to_owned().try_into()?,
                };
                match port.direction {
                    PortDirection::Output => outputs.push(endpoint),
                    PortDirection::Input => inputs.push(endpoint),
                }
            }
        }
        let mut choices = Vec::new();
        for from in &outputs {
            for to in &inputs {
                if self.check_ports(from, to).is_ok() {
                    choices.push(GraphConnection {
                        graph: self.graph.id,
                        from: from.clone(),
                        to: to.clone(),
                    });
                }
            }
        }
        Ok(choices)
    }

    fn check(&self, cable: &GraphConnection) -> Result<(), &'static str> {
        if self.graph.id != cable.graph {
            return Err("Choose ports in the same graph");
        }
        for (endpoint, side) in [
            (&cable.from, PortDirection::Output),
            (&cable.to, PortDirection::Input),
        ] {
            let ports = self.ports.get(&endpoint.node).ok_or("Missing module")?;
            if !ports
                .iter()
                .any(|p| p.direction == side && p.key == endpoint.port.as_str())
            {
                if self.graph.nodes.iter().any(|node| {
                    node.id == endpoint.node && matches!(node.definition, NodeDefinition::Script(_))
                }) {
                    return Err(SCRIPT_PORTS_UNVERIFIED);
                }
                return Err("Unverified socket. Choose a declared output and input.");
            }
        }
        self.check_ports(&cable.from, &cable.to)
    }

    fn check_ports(&self, from: &GraphEndpoint, to: &GraphEndpoint) -> Result<(), &'static str> {
        let graph = self.graph;
        if !self.native.compatible(from, to) {
            return Err("No direct cable supports these ports and signal types.");
        }
        let is_audio = !self.native.drives_control(from.node);
        if is_audio
            && graph
                .edges
                .iter()
                .any(|e| e.to == *to && !self.native.drives_control(e.from.node))
        {
            return Err("Audio input already connected. Disconnect its cable first.");
        }
        if graph.edges.iter().any(|e| e.from == *from && e.to == *to) {
            return Err("This cable already exists.");
        }
        let mut pending = vec![to.node];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(node) = pending.pop() {
            if node == from.node {
                return Err("This cable would create a cycle");
            }
            if seen.insert(node) {
                pending.extend(
                    graph
                        .edges
                        .iter()
                        .filter(|e| e.from.node == node)
                        .map(|e| e.to.node),
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn check_cable(
    graph: &GraphDefinition,
    cable: &GraphConnection,
) -> Result<(), &'static str> {
    Connections::new(graph)?.check(cable)
}

impl Song {
    pub fn check_connection(&self, cable: &GraphConnection) -> Result<(), &'static str> {
        let initial = self.core.snapshot();
        let graph = initial
            .document()
            .data()
            .instruments
            .iter()
            .map(|i| &i.patch.graph)
            .find(|g| g.id == cable.graph)
            .ok_or(VOICE_PORTS_REQUIRED)?;
        check_cable(graph, cable)
    }

    pub fn cable_hint(&self, cable: &GraphConnection) -> Result<&'static str, &'static str> {
        self.check_connection(cable)?;
        Ok("Release to connect")
    }

    pub fn connect(&mut self, cable: GraphConnection) -> Result<(), Error> {
        self.check_connection(&cable)?;
        let initial = self.core.snapshot();
        let preview = self
            .core
            .preview_connection(initial.revision().expected(), cable)
            .map_err(|d| format!("Connection preview: {d:?}"))?;
        self.apply(ProjectOperation::Graph(GraphEdit::Connect(
            preview.connection().clone(),
        )))
    }
}

#[cfg(test)]
mod tests;
