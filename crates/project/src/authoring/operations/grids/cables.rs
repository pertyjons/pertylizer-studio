//! Cable validation and dry runs for the grid editors.
use super::*;
/// Imported hosted modules can retain unfamiliar sockets. New cables use
/// declared endpoints and the same compatibility rules as the patch editor.
pub(super) fn check_mod_ports(
    data: &ProjectCandidate,
    graph: GraphId,
    from: &GraphEndpoint,
    to: &GraphEndpoint,
) -> Result<(), EditError> {
    use crate::authoring::{
        parameter_fields::ParameterOwner,
        presentation::{self, PortDirection, PortType},
    };
    let grid = data
        .mod_grids
        .iter()
        .map(|g| g.data())
        .find(|g| g.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
    let signal = |endpoint: &GraphEndpoint, direction| -> Result<PortType, EditError> {
        let node = grid
            .nodes
            .iter()
            .find(|n| n.id == endpoint.node)
            .ok_or(EditError::Missing(EntityIdentity::of(endpoint.node)))?;
        let ModGridConfig::Module { definition, .. } = &node.config else {
            // The checked ModGridCandidate validates the fixed input and output keys.
            return Ok(PortType::Control);
        };
        if let NodeDefinition::Script(script) = definition.as_ref() {
            return presentation::grid_ports::control_script(script)
                .iter()
                .any(|p| p.key == endpoint.port.as_str() && p.direction == direction)
                .then_some(PortType::Control)
                .ok_or(EditError::Invalid("Unknown control script port"));
        }
        let variant = ParameterOwner::Native(definition).variant()?;
        presentation::ports(&variant)
            .iter()
            .find(|p| p.key == endpoint.port.as_str() && p.direction == direction)
            .map(|p| p.signal)
            .ok_or(EditError::Invalid("Unknown hosted module port"))
    };
    if from.node == to.node
        || !signal(from, PortDirection::Output)?.can_drive(signal(to, PortDirection::Input)?)
    {
        return Err(EditError::Invalid("Incompatible modulation ports"));
    }
    Ok(())
}

impl GridEdit {
    /// Dry run on a private grid and allocation snapshot. Never admit an operation on hover.
    pub fn preview_cable(&self, data: &ProjectCandidate) -> Result<&'static str, &'static str> {
        let mut batch = AllocationAuthority::open(data.allocation.clone()).begin();
        let id = batch
            .allocate()
            .map_err(|_| "No edge identities available")?;
        match self {
            Self::NoteCable {
                graph,
                from,
                to,
                signal,
                input,
            } => {
                let mut grid = data
                    .note_graphs
                    .iter()
                    .find(|g| g.id == *graph)
                    .ok_or("Grid closed")?
                    .clone();
                grid.edges.push(NoteGridEdge {
                    id,
                    from: *from,
                    to: *to,
                    signal: *signal,
                    input: input.clone(),
                });
                check_topology(&grid).map_err(|_| "Invalid connection, occupied port or cycle")?;
                if *signal == NoteSignal::Gate {
                    return Ok("Connect gate");
                }
            }
            Self::ModCable { graph, from, to } => {
                check_mod_ports(data, *graph, from, to)
                    .map_err(|_| "Incompatible modulation ports")?;
                let mut grid = data
                    .mod_grids
                    .iter()
                    .find(|g| g.data().id == *graph)
                    .ok_or("Grid closed")?
                    .candidate();
                grid.edges.push(ModGridEdge {
                    id,
                    from: from.clone(),
                    to: to.clone(),
                });
                let _checked = crate::mod_grid::ModGridDefinition::try_from(grid)
                    .map_err(|_| "Invalid or occupied modulation port")?;
            }
            _ => return Err("Expected cable"),
        }
        Ok("Connect")
    }
}
