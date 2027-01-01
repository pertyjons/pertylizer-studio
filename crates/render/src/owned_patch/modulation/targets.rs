//! Resolves modulation targets.
use super::*;

pub(super) fn native_key(owner: NodeId, value: &ParameterSelector) -> Result<&str> {
    match value {
        ParameterSelector::Native(key) => Ok(key.as_str()),
        ParameterSelector::Script(_) => Err(unsupported(owner, "modulation parameter selector")),
    }
}

fn find_hosted_script(graph: &GraphDefinition, node: NodeId) -> Option<&ScriptDefinition> {
    for candidate in &graph.nodes {
        if let NodeDefinition::ModMatrix(matrix) = &candidate.definition {
            for slot in matrix.slots() {
                if let Some(script) = &slot.script
                    && script.id() == node
                {
                    return Some(script.definition());
                }
            }
        }
    }
    None
}

fn script_parameter_target(
    owner: NodeId,
    script: &ScriptDefinition,
    selector: &ParameterSelector,
) -> Result<(ParameterId, ModulationUnit, f32)> {
    let ParameterSelector::Script(id) = selector else {
        return Err(unsupported(owner, "modulation parameter selector"));
    };
    if !script
        .parameters()
        .entries()
        .iter()
        .any(|entry| entry.id == *id)
    {
        return Err(unsupported(owner, "modulation target law"));
    }
    Ok((ParameterId::new(id.as_u16()), ModulationUnit::Physical, 1.0))
}

pub(in super::super) fn resolve_parameter_target(
    graph: &GraphDefinition,
    target_node: NodeId,
    selector: &ParameterSelector,
    owner: NodeId,
) -> Result<(ParameterId, ModulationUnit, f32)> {
    if let Some(node) = graph.nodes.iter().find(|n| n.id == target_node) {
        if let NodeDefinition::Script(script) = &node.definition {
            return script_parameter_target(owner, script, selector);
        }
        let key = native_key(owner, selector)?;
        // Pitch destinations address note control. Their modulation law does
        // not expose a stored detune, frequency or pitch field for Scripts.
        return Ok(match (&node.definition, key) {
            (NodeDefinition::Oscillator(_), "pitch") => (
                parameters::SAMPLER_PITCH,
                ModulationUnit::Semitones,
                PITCH_MOD_SEMITONES,
            ),
            (NodeDefinition::Oscillator(_), "detune") => (
                parameters::SAMPLER_PITCH,
                ModulationUnit::Semitones,
                DETUNE_MOD_SEMITONES,
            ),
            (NodeDefinition::Oscillator(_), "frequency") => (
                parameters::SAMPLER_PITCH,
                ModulationUnit::Semitones,
                FREQUENCY_MOD_SEMITONES,
            ),
            (NodeDefinition::Sampler(_), "pitch") => (
                parameters::SAMPLER_PITCH,
                ModulationUnit::Semitones,
                SAMPLER_PITCH_MOD_SEMITONES,
            ),
            _ => crate::owned_patch::driven::modulation(&node.definition, key)
                .ok_or_else(|| unsupported(owner, "modulation target law"))?,
        });
    }
    if let Some(script) = find_hosted_script(graph, target_node) {
        return script_parameter_target(owner, script, selector);
    }
    Err(unsupported(owner, "modulation target binding"))
}
