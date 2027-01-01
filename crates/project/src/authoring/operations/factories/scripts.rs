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
    use crate::authoring::parameter_fields::settings;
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
