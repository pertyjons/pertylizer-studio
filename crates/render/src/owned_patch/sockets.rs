//! Maps authored sockets to engine ports.
use super::*;
use perty_project::{scripts::ScriptDomain, voice_signals::ControlMixers};

pub(super) fn authored_outlet(def: &NodeDefinition, name: &str) -> Option<PortId> {
    match (def, name) {
        (
            NodeDefinition::SpatialPanner(_)
            | NodeDefinition::KeyboardPanner(_)
            | NodeDefinition::FractalOsc(_),
            "out_l",
        ) => Some(PortId::FIRST),
        (
            NodeDefinition::SpatialPanner(_)
            | NodeDefinition::KeyboardPanner(_)
            | NodeDefinition::FractalOsc(_),
            "out_r",
        ) => Some(PortId::new(1)),
        (
            NodeDefinition::SpatialPanner(_)
            | NodeDefinition::KeyboardPanner(_)
            | NodeDefinition::FractalOsc(_),
            _,
        ) => None,
        (NodeDefinition::Euclidean(_) | NodeDefinition::RandomGates(_), "gate")
        | (NodeDefinition::TuringMachine(_), "pitch") => Some(PortId::FIRST),
        (NodeDefinition::Euclidean(_), "accent")
        | (NodeDefinition::RandomGates(_), "cv")
        | (NodeDefinition::TuringMachine(_), "gate") => Some(PortId::new(1)),
        (NodeDefinition::PitchTracker(_), "pitch_cv") => Some(PortId::FIRST),
        (NodeDefinition::PitchTracker(_) | NodeDefinition::BeatDetector(_), "gate")
        | (NodeDefinition::ChaoticOsc(_), "out_y") => Some(PortId::new(1)),
        (NodeDefinition::Fof(_), "out_l") => Some(PortId::new(1)),
        (NodeDefinition::Fof(_), "out_r") => Some(PortId::new(2)),
        (NodeDefinition::VoiceSynth(_), "out_l") => Some(PortId::new(1)),
        (NodeDefinition::VoiceSynth(_), "out_r") => Some(PortId::new(2)),
        (NodeDefinition::Oscillator(_) | NodeDefinition::GranularOsc(_), "out_l") => {
            Some(PortId::new(1))
        }
        (NodeDefinition::Oscillator(_) | NodeDefinition::GranularOsc(_), "out_r") => {
            Some(PortId::new(2))
        }
        (NodeDefinition::Oscillator(_), "phase") => Some(PortId::new(3)),
        (NodeDefinition::Amplifier(_), "out_l") => Some(PortId::new(1)),
        (NodeDefinition::Amplifier(_), "out_r") => Some(PortId::new(2)),
        (NodeDefinition::Sampler(_), "out_l") => Some(PortId::new(1)),
        (NodeDefinition::Sampler(_), "out_r") => Some(PortId::new(2)),
        (NodeDefinition::SidOscillator(_), "msb") => Some(PortId::new(1)),
        (
            NodeDefinition::Euclidean(_)
            | NodeDefinition::TuringMachine(_)
            | NodeDefinition::RandomGates(_)
            | NodeDefinition::PitchTracker(_),
            _,
        ) => None,
        (NodeDefinition::Script(script), numbered)
            if script.domain() == ScriptDomain::Control && numbered != "out" =>
        {
            let slot = perty_script::symbols::output_port_index(numbered)?.ok()?;
            Some(PortId::new(u16::from(slot)))
        }
        (_, "out") => Some(PortId::FIRST),
        _ => None,
    }
}

pub(super) fn control_mixer_input_port(
    target: &NodeDefinition,
    target_id: NodeId,
    port: &str,
    domain: SignalDomain,
    simple: &impl ControlMixers,
) -> Option<PortId> {
    if !matches!(target, NodeDefinition::Mixer(_))
        || domain != SignalDomain::Control
        || !simple.contains_control_mixer(target_id)
    {
        return None;
    }
    match port {
        "in1" => Some(PortId::new(0)),
        "in2" => Some(PortId::new(1)),
        "in3" => Some(PortId::new(2)),
        "in4" => Some(PortId::new(3)),
        "in5" => Some(PortId::new(4)),
        "in6" => Some(PortId::new(5)),
        "in7" => Some(PortId::new(6)),
        "in8" => Some(PortId::new(7)),
        _ => None,
    }
}

pub(super) fn oscillator_audio_modulation_port(
    target: &NodeDefinition,
    port: &str,
    domain: SignalDomain,
) -> Option<PortId> {
    if !matches!(target, NodeDefinition::Oscillator(_)) || domain != SignalDomain::Audio {
        return None;
    }
    match port {
        "fm" => Some(PortId::new(5)),
        "pm" => Some(PortId::new(6)),
        "pwm" => Some(PortId::new(7)),
        "cross_mod" => Some(PortId::new(8)),
        _ => None,
    }
}
