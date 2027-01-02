//! Script source and binding factories with target checks.
use super::*;
use crate::{
    authoring::parameter_fields::FieldError,
    mod_matrix::{ControlScriptNode, ModMatrixPosition, ModMatrixSlot},
    values::BipolarAmount,
};

pub(in super::super) fn script_source(
    candidate: &mut ProjectCandidate,
    graph: GraphId,
    node: NodeId,
    source: ScriptSourceText,
    reserve_names: Vec<ParameterKey>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    if let Some(grid) = candidate
        .mod_grids
        .iter_mut()
        .find(|g| g.data().id == graph)
    {
        let mut data = grid.data().clone();
        let entry = data
            .nodes
            .iter_mut()
            .find(|n| n.id == node)
            .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
        let crate::mod_grid::ModGridConfig::Module { definition } = &mut entry.config else {
            return Err(EditError::ParameterKind);
        };
        let NodeDefinition::Script(script_def) = definition.as_mut() else {
            return Err(EditError::ParameterKind);
        };
        *script_def = script_def.stage_source(source, reserve_names)?;
        *grid = crate::mod_grid::ModGridDefinition::try_from(data)
            .map_err(|_| EditError::Invalid("invalid Mod Grid after script source edit"))?;
        touched.insert(EditedEntity::Node(node));
        return Ok(());
    }
    let (module, definition) =
        if let Some(patch) = candidate.dsp_patch_graphs_mut().find(|g| g.id == graph) {
            patch
                .script_mut(node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?
        } else if let Some(chain) = candidate.dsp_effect_chains_mut().find(|c| c.id == graph) {
            chain
                .script_mut(node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?
        } else {
            return Err(EditError::Missing(EntityIdentity::of(node)));
        };
    *definition = definition.stage_source(source, reserve_names)?;
    touched.insert(EditedEntity::Node(module));
    Ok(())
}

/// Replaces a Script's binding table after validating every target port and
/// parameter key against the containing graph's declared node ports and parameter domains.
pub(in super::super) fn script_bindings(
    candidate: &mut ProjectCandidate,
    graph: GraphId,
    node: NodeId,
    bindings: crate::script_bindings::ScriptBindingTable,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let (module, definition) =
        if let Some(target_graph) = candidate.dsp_patch_graphs_mut().find(|g| g.id == graph) {
            validate_script_binding_targets(&|id| target_graph.node(id), &bindings)?;
            target_graph
                .script_mut(node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?
        } else if let Some(chain) = candidate.dsp_effect_chains_mut().find(|c| c.id == graph) {
            validate_script_binding_targets(&|id| chain.node(id), &bindings)?;
            chain
                .script_mut(node)
                .ok_or(EditError::Missing(EntityIdentity::of(node)))?
        } else {
            return Err(EditError::Missing(EntityIdentity::of(graph)));
        };
    *definition = definition.with_bindings(bindings);
    touched.insert(EditedEntity::Node(module));
    Ok(())
}

/// A Script that has held nothing before `source`.
pub(super) fn new_script(
    domain: ScriptDomain,
    state: crate::identity::ScriptStateId,
    source: ScriptSourceText,
    reserve_names: Vec<ParameterKey>,
) -> Result<ScriptDefinition, EditError> {
    let (parameters, bindings) = (ScriptParameterState::empty(), ScriptBindingTable::empty());
    let empty = ScriptDefinition::new(domain, source.clone(), state, parameters, bindings);
    Ok(empty.stage_source(source, reserve_names)?)
}

pub(in super::super) fn row_script(
    id: NodeId,
    state: crate::identity::ScriptStateId,
    source: ScriptSourceText,
    reserve_names: Vec<ParameterKey>,
) -> Result<ControlScriptNode, EditError> {
    let definition = new_script(ScriptDomain::Control, state, source, reserve_names)?;
    ControlScriptNode::new(id, String::new(), definition)
        .map_err(|error| FieldError::from(error).into())
}

/// Gives a Mod Matrix row a Script, or removes the row.
pub(in super::super) fn row(
    candidate: &mut ProjectCandidate,
    graph: GraphId,
    node: NodeId,
    row: ModMatrixPosition,
    script: Option<ControlScriptNode>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let target = if let Some(patch) = candidate.dsp_patch_graphs_mut().find(|g| g.id == graph) {
        patch.nodes.iter_mut().find(|n| n.id == node)
    } else if let Some(chain) = candidate.dsp_effect_chains_mut().find(|c| c.id == graph) {
        chain.node_mut(node)
    } else {
        None
    }
    .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
    let NodeDefinition::ModMatrix(matrix) = &mut target.definition else {
        return Err(EditError::ParameterKind);
    };
    let mut slots = matrix.slots().to_vec();
    let old = slots.iter().position(|slot| slot.position == row);
    let old = old.map(|index| slots.remove(index));
    if let Some(script) = script {
        let mut slot = old.unwrap_or_else(|| ModMatrixSlot::empty(row));
        if slot.script.is_some() {
            return Err(EditError::Invalid("the Mod Matrix row has a Script"));
        }
        if slot.amount == BipolarAmount::ZERO {
            slot.amount = BipolarAmount::FULL;
        }
        slot.source = None;
        slot.script = Some(script);
        slots.push(slot);
    } else if old.is_none() {
        return Err(EditError::Invalid("the Mod Matrix has no such row"));
    }
    **matrix = matrix.with_slots(slots).map_err(FieldError::from)?;
    touched.insert(EditedEntity::Node(node));
    Ok(())
}

fn validate_script_binding_targets<'a>(
    lookup: &impl Fn(NodeId) -> Option<&'a GraphNode>,
    bindings: &crate::script_bindings::ScriptBindingTable,
) -> Result<(), EditError> {
    use crate::authoring::parameter_fields::settings;
    use crate::script_bindings::{ScriptBindingTarget, ScriptParameterAddress};

    for row in bindings.rows() {
        match &row.target {
            ScriptBindingTarget::Constant(_) => {}
            ScriptBindingTarget::Signal { node, port } => {
                let target_node =
                    lookup(*node).ok_or(EditError::Missing(EntityIdentity::of(*node)))?;
                if !is_valid_script_output_port(&target_node.definition, port.as_str(), false) {
                    return Err(EditError::Invalid(
                        "script binding target port does not exist as an output on target node",
                    ));
                }
            }
            ScriptBindingTarget::AudioSignal { node, port, .. } => {
                let target_node =
                    lookup(*node).ok_or(EditError::Missing(EntityIdentity::of(*node)))?;
                if !is_valid_script_output_port(&target_node.definition, port.as_str(), true) {
                    return Err(EditError::Invalid(
                        "script binding audio target port does not exist as an audio output on target node",
                    ));
                }
            }
            ScriptBindingTarget::Parameter { address, .. } => match address {
                ScriptParameterAddress::Script { .. } => {
                    // Validated against root and hosted Script nodes by `ScriptBindingTable::validate_in_nodes`.
                }
                ScriptParameterAddress::Native { node, parameter } => {
                    let target_node =
                        lookup(*node).ok_or(EditError::Missing(EntityIdentity::of(*node)))?;
                    if matches!(target_node.definition, NodeDefinition::Script(_)) {
                        return Err(EditError::ParameterKind);
                    }
                    let key = parameter.as_str();
                    let pitch = matches!(target_node.definition, NodeDefinition::Oscillator(_))
                        && key == "pitch";
                    let found = settings(&target_node.definition)
                        .map_err(|_| EditError::ParameterKind)?
                        .iter()
                        .any(|(domain, position)| domain.key_at(*position) == key);
                    if !found && !pitch {
                        return Err(EditError::Invalid(
                            "script binding target parameter does not exist on target node",
                        ));
                    }
                }
            },
        }
    }

    Ok(())
}

fn is_valid_script_output_port(definition: &NodeDefinition, port: &str, audio_only: bool) -> bool {
    use crate::authoring::presentation::{self, PortDirection, PortType};
    if !audio_only
        && matches!(definition, NodeDefinition::KineticModulator(_))
        && matches!(port, "vel" | "acc")
    {
        return true;
    }
    let Ok(ports) = presentation::node_ports(definition) else {
        return false;
    };
    let port = match definition {
        NodeDefinition::Script(script) if script.domain() == ScriptDomain::Control => {
            presentation::socket_key(port)
        }
        _ => port,
    };
    ports.iter().any(|entry| {
        entry.direction == PortDirection::Output
            && entry.key == port
            && (!audio_only || entry.signal == PortType::Audio)
    })
}
