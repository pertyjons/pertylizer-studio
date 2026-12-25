//! Script source and binding factories with target checks.
use super::*;

pub(in super::super) fn script_source(
    candidate: &mut ProjectCandidate,
    graph: GraphId,
    node: NodeId,
    source: ScriptSourceText,
    reserve_names: Vec<ParameterKey>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let target = candidate
        .dsp_graphs_mut()
        .find(|g| g.id == graph)
        .and_then(|g| g.nodes.iter_mut().find(|n| n.id == node))
        .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
    let NodeDefinition::Script(definition) = &mut target.definition else {
        return Err(EditError::ParameterKind);
    };
    *definition = definition.stage_source(source, reserve_names)?;
    touched.insert(EditedEntity::Node(node));
    Ok(())
}

/// Replaces a root Script's binding table after validating every target port and
/// parameter key against the containing graph's declared node ports and parameter domains.
pub(in super::super) fn script_bindings(
    candidate: &mut ProjectCandidate,
    graph: GraphId,
    node: NodeId,
    bindings: crate::script_bindings::ScriptBindingTable,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let target_graph = candidate
        .dsp_graphs_mut()
        .find(|g| g.id == graph)
        .ok_or(EditError::Missing(EntityIdentity::of(graph)))?;
    if !target_graph
        .nodes
        .iter()
        .any(|n| n.id == node && matches!(n.definition, NodeDefinition::Script(_)))
    {
        return if target_graph.nodes.iter().any(|n| n.id == node) {
            Err(EditError::ParameterKind)
        } else {
            Err(EditError::Missing(EntityIdentity::of(node)))
        };
    }
    validate_script_binding_targets_in_graph(target_graph, &bindings)?;
    let target = target_graph
        .nodes
        .iter_mut()
        .find(|n| n.id == node)
        .ok_or(EditError::Missing(EntityIdentity::of(node)))?;
    let NodeDefinition::Script(definition) = &mut target.definition else {
        return Err(EditError::ParameterKind);
    };
    *definition = definition.with_bindings(bindings);
    touched.insert(EditedEntity::Node(node));
    Ok(())
}

fn validate_script_binding_targets_in_graph(
    graph: &GraphDefinition,
    bindings: &crate::script_bindings::ScriptBindingTable,
) -> Result<(), EditError> {
    use crate::authoring::{parameter_domains, parameter_fields::ParameterOwner};
    use crate::script_bindings::{ScriptBindingTarget, ScriptParameterAddress};

    for row in bindings.rows() {
        match &row.target {
            ScriptBindingTarget::Constant(_) => {}
            ScriptBindingTarget::Signal { node, port } => {
                let target_node = graph
                    .nodes
                    .iter()
                    .find(|n| n.id == *node)
                    .ok_or(EditError::Missing(EntityIdentity::of(*node)))?;
                if !is_valid_script_output_port(&target_node.definition, port.as_str(), false) {
                    return Err(EditError::Invalid(
                        "script binding target port does not exist as an output on target node",
                    ));
                }
            }
            ScriptBindingTarget::AudioSignal { node, port, .. } => {
                let target_node = graph
                    .nodes
                    .iter()
                    .find(|n| n.id == *node)
                    .ok_or(EditError::Missing(EntityIdentity::of(*node)))?;
                if !is_valid_script_output_port(&target_node.definition, port.as_str(), true) {
                    return Err(EditError::Invalid(
                        "script binding audio target port does not exist as an audio output on target node",
                    ));
                }
            }
            ScriptBindingTarget::Parameter { address, .. } => match address {
                ScriptParameterAddress::Script { .. } => {
                    // Validated against root and hosted Script nodes by `ScriptBindingTable::validate_in_graph`.
                }
                ScriptParameterAddress::Native { node, parameter } => {
                    let target_node = graph
                        .nodes
                        .iter()
                        .find(|n| n.id == *node)
                        .ok_or(EditError::Missing(EntityIdentity::of(*node)))?;
                    if matches!(target_node.definition, NodeDefinition::Script(_)) {
                        return Err(EditError::ParameterKind);
                    }
                    let variant = ParameterOwner::Native(&target_node.definition)
                        .variant()
                        .map_err(|_| EditError::ParameterKind)?;
                    let key = parameter.as_str();
                    let static_match = parameter_domains::fields(&variant)
                        .any(|domain| domain.path.trim_start_matches('/') == key);
                    let dynamic_match = match &target_node.definition {
                        NodeDefinition::Mseg(mseg) => is_mseg_segment_key(mseg, key),
                        NodeDefinition::ModMatrix(matrix) => {
                            key == "grid_size" || is_mod_matrix_slot_key(matrix, key)
                        }
                        NodeDefinition::Oscillator(_) => key == "pitch",
                        _ => false,
                    };
                    if !static_match && !dynamic_match {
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
    use crate::authoring::{
        parameter_fields::ParameterOwner,
        presentation::{self, PortDirection, PortType},
    };
    if let NodeDefinition::Script(script) = definition {
        return match script.domain() {
            crate::scripts::ScriptDomain::AudioMono => matches!(port, "out"),
            crate::scripts::ScriptDomain::AudioStereo => matches!(port, "out" | "out_l" | "out_r"),
            crate::scripts::ScriptDomain::Control => {
                !audio_only && matches!(port, "out" | "out1" | "out2" | "out3" | "out4")
            }
        };
    }
    if !audio_only
        && matches!(definition, NodeDefinition::KineticModulator(_))
        && matches!(port, "vel" | "acc")
    {
        return true;
    }
    let Ok(variant) = ParameterOwner::Native(definition).variant() else {
        return false;
    };
    presentation::ports(&variant).iter().any(|entry| {
        entry.direction == PortDirection::Output
            && entry.key == port
            && (!audio_only || entry.signal == PortType::Audio)
    })
}

fn is_mseg_segment_key(mseg: &crate::native::MsegDefinition, key: &str) -> bool {
    use crate::native::{MsegSegmentParameter, MsegSegmentSlot};
    let Some(rest) = key.strip_prefix("seg") else {
        return false;
    };
    let Some((slot_str, suffix)) = rest.split_once('_') else {
        return false;
    };
    let Ok(slot_num) = slot_str.parse::<u8>() else {
        return false;
    };
    if slot_num >= mseg.active_count().as_u8() {
        return false;
    }
    let Ok(slot) = MsegSegmentSlot::try_from(slot_num) else {
        return false;
    };
    let role = match suffix {
        "time" => MsegSegmentParameter::Time,
        "level" => MsegSegmentParameter::Level,
        "curve" => MsegSegmentParameter::Curve,
        _ => return false,
    };
    slot.parameter_key(role)
        .is_ok_and(|expected| expected.as_str() == key)
}

fn is_mod_matrix_slot_key(matrix: &crate::mod_matrix::ModMatrixDefinition, key: &str) -> bool {
    use crate::mod_matrix::{ModMatrixParameter, ModMatrixPosition};
    let Some(rest) = key.strip_prefix("slot_") else {
        return false;
    };
    let Some((slot_str, suffix)) = rest.split_once('_') else {
        return false;
    };
    let Ok(slot_one_based) = slot_str.parse::<u8>() else {
        return false;
    };
    let Some(slot_zero_based) = slot_one_based.checked_sub(1) else {
        return false;
    };
    if usize::from(slot_zero_based) >= matrix.grid_size().slot_count() {
        return false;
    }
    let Ok(position) = ModMatrixPosition::try_from(slot_zero_based) else {
        return false;
    };
    let role = match suffix {
        "amount" => ModMatrixParameter::Amount,
        "enabled" => ModMatrixParameter::Enabled,
        _ => return false,
    };
    position
        .parameter_key(role)
        .is_ok_and(|expected| expected.as_str() == key)
}
