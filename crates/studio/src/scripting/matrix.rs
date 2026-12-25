//! Keep canvas marks in sync with explicitly authored Mod Matrix slots.
use crate::document::Error;
use perty_project::{
    graph::{GraphDefinition, NodeDefinition},
    identity::NodeId,
    mod_matrix::{ModMatrixPosition, ModulationParameter, ModulationSource},
    parameter_reference::ParameterSelector,
};

/// A slot that holds a route or half of one, for marks outside the matrix's
/// card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteEnds {
    pub matrix: NodeId,
    pub slot: ModMatrixPosition,
    pub source: Option<ModulationSource>,
    pub destination: Option<ModulationParameter>,
}

impl RouteEnds {
    /// The node and output a signal source reads.
    pub fn socket(&self) -> Option<(NodeId, &str)> {
        match &self.source {
            Some(ModulationSource::Signal { node, port }) => Some((*node, port.as_str())),
            _ => None,
        }
    }

    /// The node and the key of the dial the route modulates: a native
    /// field, `cutoff`, or a Script parameter as its card keys it,
    /// `parameters-3`.
    pub fn field(&self) -> Option<(NodeId, String)> {
        let destination = self.destination.as_ref()?;
        let key = match &destination.parameter {
            ParameterSelector::Native(key) => key.as_str().to_owned(),
            ParameterSelector::Script(id) => format!("parameters-{}", id.as_u16()),
        };
        Some((destination.node, key))
    }

    /// The nodes the route joins, other than its matrix.
    pub fn ends(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.socket()
            .map(|(node, _)| node)
            .into_iter()
            .chain(self.destination.as_ref().map(|d| d.node))
    }
}

/// Every slot of a graph's matrices that names a source or a destination, in
/// matrix and slot order.
pub(crate) fn routes(graph: &GraphDefinition) -> Vec<RouteEnds> {
    let mut found = Vec::new();
    for node in &graph.nodes {
        let NodeDefinition::ModMatrix(matrix) = &node.definition else {
            continue;
        };
        for entry in matrix.slots() {
            if entry.source.is_some() || entry.destination.is_some() {
                found.push(RouteEnds {
                    matrix: node.id,
                    slot: entry.position,
                    source: entry.source.clone(),
                    destination: entry.destination.clone(),
                });
            }
        }
    }
    found
}

/// The end of a route a slot field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Source,
    Destination,
}

impl End {
    pub const BOTH: [Self; 2] = [Self::Source, Self::Destination];

    /// The field's path in its slot, `/slots/3/source`. The register
    /// addresses a slot by its index in the array, which is its position: a
    /// matrix holds every position once, in order.
    pub fn path(self, slot: ModMatrixPosition) -> String {
        let index = slot.as_u8();
        match self {
            Self::Source => format!("/slots/{index}/source"),
            Self::Destination => format!("/slots/{index}/destination"),
        }
    }
}

/// Brings a list of routes to one slot field's new native value, keeping the
/// list in matrix and slot order. A slot with neither end leaves the list.
pub(crate) fn follow(
    list: &mut Vec<RouteEnds>,
    order: &[NodeId],
    matrix: NodeId,
    slot: ModMatrixPosition,
    end: End,
    value: &serde_json::Value,
) -> Result<(), Error> {
    // Decode before touching the list, so a refused value changes nothing.
    let (source, destination) = match end {
        End::Source => (Some(serde_json::from_value(value.clone())?), None),
        End::Destination => (None, Some(serde_json::from_value(value.clone())?)),
    };
    let at = list
        .iter()
        .position(|r| r.matrix == matrix && r.slot == slot);
    let mut route = at.map_or_else(
        || RouteEnds {
            matrix,
            slot,
            source: None,
            destination: None,
        },
        |at| list.remove(at),
    );
    if let Some(source) = source {
        route.source = source;
    }
    if let Some(destination) = destination {
        route.destination = destination;
    }
    if route.source.is_some() || route.destination.is_some() {
        list.push(route);
    }
    let rank = |id: NodeId| order.iter().position(|o| *o == id);
    list.sort_by_key(|r| (rank(r.matrix), r.slot));
    Ok(())
}

#[cfg(test)]
mod tests;
