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
            _ => physical_field(&node.definition, key)
                .ok_or_else(|| unsupported(owner, "modulation target law"))?,
        });
    }
    if let Some(script) = find_hosted_script(graph, target_node) {
        return script_parameter_target(owner, script, selector);
    }
    Err(unsupported(owner, "modulation target binding"))
}

/// Native fields with a readable base value. The unit and scale describe
/// modulation depth only. Scripts read the underlying physical value.
pub(in super::super) fn physical_field(
    def: &NodeDefinition,
    key: &str,
) -> Option<(ParameterId, ModulationUnit, f32)> {
    Some(match (def, key) {
        (NodeDefinition::Filter(_), "cutoff") => (
            parameters::FILTER_CUTOFF,
            ModulationUnit::Semitones,
            CUTOFF_MOD_SEMITONES,
        ),
        (NodeDefinition::Filter(_), "resonance") => (
            parameters::FILTER_RESONANCE,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Oscillator(_), "level") => {
            (parameters::OSCILLATOR_LEVEL, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Amplifier(_), "level") => (
            parameters::VOICE_AMPLIFIER_LEVEL,
            ModulationUnit::Decibels,
            AMP_LEVEL_MOD_DECIBELS,
        ),
        (NodeDefinition::Amplifier(_), "pan") => (
            parameters::VOICE_AMPLIFIER_PAN,
            ModulationUnit::Bipolar,
            1.0,
        ),
        (NodeDefinition::Lfo(_), "rate") => (
            parameters::LFO_RATE,
            ModulationUnit::Semitones,
            LFO_RATE_MOD_SEMITONES,
        ),
        (NodeDefinition::Lfo(_), "depth") => {
            (parameters::LFO_DEPTH, ModulationUnit::Normalized, 1.0)
        }
        (NodeDefinition::Envelope(_), "attack") => {
            (parameters::ENVELOPE_ATTACK, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Envelope(_), "decay") => {
            (parameters::ENVELOPE_DECAY, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Envelope(_), "sustain") => (
            parameters::ENVELOPE_SUSTAIN,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Envelope(_), "release") => {
            (parameters::ENVELOPE_RELEASE, ModulationUnit::Physical, 1.0)
        }
        (NodeDefinition::Envelope(_), "velocity_sensitivity") => (
            parameters::ENVELOPE_VELOCITY_SENSITIVITY,
            ModulationUnit::Normalized,
            1.0,
        ),
        (NodeDefinition::Sampler(_), "level") => (
            parameters::SAMPLER_LEVEL,
            ModulationUnit::Decibels,
            SAMPLER_LEVEL_MOD_DECIBELS,
        ),
        (NodeDefinition::Sampler(_), "velocity_sensitivity") => (
            parameters::SAMPLER_VELOCITY_SENSITIVITY,
            ModulationUnit::Normalized,
            1.0,
        ),
        _ => return crate::owned_patch::driven::modulation(def, key),
    })
}
