//! Reads authored values and maps curve positions.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::owned_patch) enum ValueMap {
    /// Direct `[0, 1]` linear value.
    Unit,
    /// Linear amplitude scaled to `[0, 2]` (master/instance/patch trim).
    TrimGain,
    /// Bipolar `[-1, 1]` from `[0, 1]`.
    Bipolar,
    /// Thresholded boolean (`>= 0.5 => 1.0`, `< 0.5 => 0.0`).
    Bool,
    /// Logarithmic frequency sweep `[min_hz, max_hz]`.
    LogRange { min: f32, max: f32 },
    /// Linear physical range `[min, max]`.
    LinearRange { min: f32, max: f32 },
}

impl ValueMap {
    pub(in crate::owned_patch) fn map(self, unit: f32) -> f32 {
        let u = unit.clamp(0.0, 1.0);
        match self {
            Self::Unit => u,
            Self::TrimGain => u * 2.0,
            Self::Bipolar => u * 2.0 - 1.0,
            Self::Bool => {
                if u >= 0.5 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::LogRange { min, max } => min * (max / min).powf(u),
            Self::LinearRange { min, max } => min + (max - min) * u,
        }
    }
}

pub(super) fn evaluate_curve(v0: f32, v1: f32, t: f64, curve: AutomationCurve) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let shaped = match curve {
        AutomationCurve::Step => 0.0,
        AutomationCurve::Linear => t,
        AutomationCurve::Exponential(strength) => {
            let k = f64::from(strength.as_i8()) / 127.0;
            if k >= 0.0 {
                t.powf(1.0 + 3.0 * k)
            } else {
                1.0 - (1.0 - t).powf(1.0 - 3.0 * k)
            }
        }
        AutomationCurve::SCurve => t * t * (3.0 - 2.0 * t),
    };
    (f64::from(v0) + (f64::from(v1) - f64::from(v0)) * shaped) as f32
}

pub(super) fn find_authored_node(snapshot: &ProjectSnapshot, id: NodeId) -> Option<&GraphNode> {
    let data = snapshot.document().data();
    for inst in &data.instruments {
        if let Some(node) = inst.patch.graph.nodes.iter().find(|n| n.id == id) {
            return Some(node);
        }
        if let Some(node) = inst.channel.inserts.nodes.iter().find(|n| n.id == id) {
            return Some(node);
        }
    }
    for bus in &data.returns {
        if let Some(node) = bus.effects.nodes.iter().find(|n| n.id == id) {
            return Some(node);
        }
    }
    data.master.effects.nodes.iter().find(|n| n.id == id)
}

pub(super) fn node_parameter(
    node: &GraphNode,
    selector: &ParameterSelector,
) -> Result<(perty_engine::ir::ParameterId, ValueMap)> {
    if let NodeDefinition::Script(script) = &node.definition {
        let ParameterSelector::Script(param_id) = selector else {
            return Err(unsupported(node.id, "automation parameter selector"));
        };
        let _entry = script
            .parameters()
            .entries()
            .iter()
            .find(|e| e.id == *param_id)
            .ok_or_else(|| unsupported(node.id, "automation script parameter"))?;
        return Ok((
            perty_engine::ir::ParameterId::new(param_id.as_u16()),
            ValueMap::Unit,
        ));
    }
    let ParameterSelector::Native(key) = selector else {
        return Err(unsupported(node.id, "automation parameter selector"));
    };
    Ok(match (&node.definition, key.as_str()) {
        (NodeDefinition::Filter(_), "cutoff") => (
            parameters::FILTER_CUTOFF,
            ValueMap::LogRange {
                min: 20.0,
                max: 20_000.0,
            },
        ),
        (NodeDefinition::Filter(_), "resonance") => (parameters::FILTER_RESONANCE, ValueMap::Unit),
        (NodeDefinition::Oscillator(_), "level") => (parameters::OSCILLATOR_LEVEL, ValueMap::Unit),
        // V1 projects name it `uni_detune`.
        (NodeDefinition::Oscillator(_), "unison_detune" | "uni_detune") => (
            parameters::OSCILLATOR_UNISON_DETUNE,
            ValueMap::LinearRange {
                min: 0.0,
                max: 100.0,
            },
        ),
        (NodeDefinition::SidOscillator(_), "pw_reg") => {
            (parameters::SID_OSCILLATOR_PULSE_WIDTH, ValueMap::Unit)
        }
        (NodeDefinition::Reverb(_), "mix") => (parameters::REVERB_MIX, ValueMap::Unit),
        (NodeDefinition::Amplifier(_), "level") => {
            (parameters::VOICE_AMPLIFIER_LEVEL, ValueMap::Unit)
        }
        (NodeDefinition::Amplifier(_), "pan") => {
            (parameters::VOICE_AMPLIFIER_PAN, ValueMap::Bipolar)
        }
        (NodeDefinition::Lfo(_), "rate") => (
            parameters::LFO_RATE,
            ValueMap::LogRange {
                min: 0.05,
                max: 20.0,
            },
        ),
        (NodeDefinition::Lfo(_), "depth") => (parameters::LFO_DEPTH, ValueMap::Unit),
        (NodeDefinition::Envelope(_), "attack") => (
            parameters::ENVELOPE_ATTACK,
            ValueMap::LinearRange {
                min: 0.0,
                max: 10.0,
            },
        ),
        (NodeDefinition::Envelope(_), "decay") => (
            parameters::ENVELOPE_DECAY,
            ValueMap::LinearRange {
                min: 0.0,
                max: 10.0,
            },
        ),
        (NodeDefinition::Envelope(_), "sustain") => (parameters::ENVELOPE_SUSTAIN, ValueMap::Unit),
        (NodeDefinition::Envelope(_), "release") => (
            parameters::ENVELOPE_RELEASE,
            ValueMap::LinearRange {
                min: 0.0,
                max: 10.0,
            },
        ),
        (NodeDefinition::Envelope(_), "velocity_sensitivity") => {
            (parameters::ENVELOPE_VELOCITY_SENSITIVITY, ValueMap::Unit)
        }
        (NodeDefinition::Sampler(_), "level") => (parameters::SAMPLER_LEVEL, ValueMap::Unit),
        (NodeDefinition::Sampler(_), "velocity_sensitivity") => {
            (parameters::SAMPLER_VELOCITY_SENSITIVITY, ValueMap::Unit)
        }
        (NodeDefinition::Distortion(_), "drive") => (parameters::DISTORTION_DRIVE, ValueMap::Unit),
        (NodeDefinition::Distortion(_), "tone") => (parameters::DISTORTION_TONE, ValueMap::Unit),
        (NodeDefinition::Distortion(_), "mix") => (parameters::DISTORTION_MIX, ValueMap::Unit),
        (NodeDefinition::Delay(_), "time_left") => (
            parameters::DELAY_TIME_LEFT,
            ValueMap::LinearRange {
                min: 0.001,
                max: 2.0,
            },
        ),
        (NodeDefinition::Delay(_), "time_right") => (
            parameters::DELAY_TIME_RIGHT,
            ValueMap::LinearRange {
                min: 0.001,
                max: 2.0,
            },
        ),
        (NodeDefinition::Delay(_), "feedback") => (parameters::DELAY_FEEDBACK, ValueMap::Unit),
        (NodeDefinition::Delay(_), "mix") => (parameters::DELAY_MIX, ValueMap::Unit),
        (NodeDefinition::Delay(_), "high_cut_position" | "tone") => {
            (parameters::DELAY_TONE, ValueMap::Unit)
        }
        (NodeDefinition::SpectralBlur(_), "freeze") => {
            (parameters::SPECTRAL_BLUR_FREEZE, ValueMap::Bool)
        }
        (NodeDefinition::GranularFx(_), "freeze") => {
            (parameters::GRANULAR_FX_FREEZE, ValueMap::Bool)
        }
        (definition, key) => crate::owned_patch::driven::automation(definition, key)
            .ok_or_else(|| unsupported(node.id, "automation node parameter"))?,
    })
}
