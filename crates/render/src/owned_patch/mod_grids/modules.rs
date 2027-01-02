//! Lowers Mod Grid modules and their sockets.
use super::*;

pub(super) fn lower_module_kind(
    snapshot: &ProjectSnapshot,
    definition: &NodeDefinition,
    node_id: NodeId,
) -> Lowered<IrNodeKind> {
    if let NodeDefinition::Mixer(value) = definition {
        return Ok(IrNodeKind::ControlMixer {
            settings: perty_engine::voice::MixerSettings {
                input_levels: value.input_levels.map(|v| v.as_gain()),
                master: value.master.as_gain(),
                mute: value.mute,
                limiter_enabled: value.limiter_enabled,
            },
        });
    }
    if !matches!(
        definition,
        NodeDefinition::Lfo(_)
            | NodeDefinition::Mseg(_)
            | NodeDefinition::DriftGenerator(_)
            | NodeDefinition::ChaoticOsc(_)
            | NodeDefinition::SlewLimiter(_)
            | NodeDefinition::SampleHold(_)
            | NodeDefinition::ClockDivider(_)
            | NodeDefinition::Attenuverter(_)
            | NodeDefinition::EnvelopeFollower(_)
            | NodeDefinition::BeatDetector(_)
            | NodeDefinition::PitchTracker(_)
            | NodeDefinition::Euclidean(_)
            | NodeDefinition::RandomGates(_)
            | NodeDefinition::TuringMachine(_)
            | NodeDefinition::KineticModulator(_)
    ) {
        return Err(ModGridRefusal::ModuleKind.into());
    }
    let data = snapshot.document().data();
    let synth_node = GraphNode {
        id: node_id,
        description: String::new(),
        definition: definition.clone(),
    };
    let mut kind = native_kinds::kind(&synth_node, Some(&data.transport))?
        .ok_or(ModGridRefusal::ModuleKind)?;
    match &mut kind {
        IrNodeKind::Euclidean { settings } => {
            settings.tempo = clock_tempo(&data.transport)?;
        }
        IrNodeKind::RandomGates { settings } => {
            settings.tempo = clock_tempo(&data.transport)?;
        }
        IrNodeKind::TuringMachine { settings } => {
            settings.tempo = clock_tempo(&data.transport)?;
        }
        _ => {}
    }
    Ok(kind)
}

/// The outputs of a grid module. Every one of them is a control signal.
pub(super) fn module_outlets(config: &ModGridConfig) -> &'static [(&'static str, PortId)] {
    const OUT: &[(&str, PortId)] = &[("out", PortId::FIRST)];
    const BEAT: &[(&str, PortId)] = &[("out", PortId::FIRST), ("gate", PortId::new(1))];
    const PITCH: &[(&str, PortId)] = &[("pitch_cv", PortId::FIRST), ("gate", PortId::new(1))];
    const CHAOTIC: &[(&str, PortId)] = &[("out", PortId::FIRST), ("out_y", PortId::new(1))];
    const EUCLIDEAN: &[(&str, PortId)] = &[("gate", PortId::FIRST), ("accent", PortId::new(1))];
    const RANDOM: &[(&str, PortId)] = &[("gate", PortId::FIRST), ("cv", PortId::new(1))];
    const TURING: &[(&str, PortId)] = &[("pitch", PortId::FIRST), ("gate", PortId::new(1))];
    const SCRIPT: &[(&str, PortId)] = &[
        ("out1", PortId::FIRST),
        ("out2", PortId::new(1)),
        ("out3", PortId::new(2)),
        ("out4", PortId::new(3)),
    ];
    match config {
        ModGridConfig::Macro { .. }
        | ModGridConfig::Transport { .. }
        | ModGridConfig::MidiCc { .. }
        | ModGridConfig::AudioTap { .. } => OUT,
        ModGridConfig::Module { definition, .. } => match definition.as_ref() {
            NodeDefinition::Lfo(_)
            | NodeDefinition::Mseg(_)
            | NodeDefinition::DriftGenerator(_)
            | NodeDefinition::Mixer(_)
            | NodeDefinition::SlewLimiter(_)
            | NodeDefinition::SampleHold(_)
            | NodeDefinition::ClockDivider(_)
            | NodeDefinition::Attenuverter(_)
            | NodeDefinition::EnvelopeFollower(_)
            | NodeDefinition::KineticModulator(_) => OUT,
            NodeDefinition::BeatDetector(_) => BEAT,
            NodeDefinition::PitchTracker(_) => PITCH,
            NodeDefinition::ChaoticOsc(_) => CHAOTIC,
            NodeDefinition::Euclidean(_) => EUCLIDEAN,
            NodeDefinition::RandomGates(_) => RANDOM,
            NodeDefinition::TuringMachine(_) => TURING,
            NodeDefinition::Script(script)
                if script.domain() == perty_project::scripts::ScriptDomain::Control =>
            {
                SCRIPT
            }
            _ => &[],
        },
        ModGridConfig::Target { .. } => &[],
    }
}

pub(super) fn module_outlet(config: &ModGridConfig, port: &str) -> Option<(PortId, SignalDomain)> {
    if let ModGridConfig::Module { definition } = config
        && let NodeDefinition::Script(script) = definition.as_ref()
        && script.domain() == perty_project::scripts::ScriptDomain::Control
        && port == "out"
    {
        return Some((PortId::FIRST, SignalDomain::Control));
    }
    module_outlets(config)
        .iter()
        .find_map(|(name, id)| (*name == port).then_some((*id, SignalDomain::Control)))
}

pub(super) fn module_inlet(config: &ModGridConfig, port: &str) -> Option<(PortId, SignalDomain)> {
    match config {
        ModGridConfig::Module { definition, .. } => match (definition.as_ref(), port) {
            (NodeDefinition::Lfo(_), "retrigger") => Some((PortId::FIRST, SignalDomain::Control)),
            (NodeDefinition::Lfo(_), "rate_cv") => Some((PortId::new(1), SignalDomain::Control)),
            (NodeDefinition::Mseg(_), "gate") => Some((PortId::FIRST, SignalDomain::Control)),
            (NodeDefinition::Mseg(_), "trigger") => Some((PortId::new(1), SignalDomain::Control)),
            (NodeDefinition::DriftGenerator(_), "rate_cv") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::ChaoticOsc(_), "reset") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::ChaoticOsc(_), "rate_cv") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            (NodeDefinition::Mixer(_), port) => {
                sockets::mixer_input_port(port).map(|id| (id, SignalDomain::Control))
            }
            (NodeDefinition::SlewLimiter(_), "in") => Some((PortId::FIRST, SignalDomain::Control)),
            (NodeDefinition::SlewLimiter(_), "rise_cv") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            (NodeDefinition::SlewLimiter(_), "fall_cv") => {
                Some((PortId::new(2), SignalDomain::Control))
            }
            (NodeDefinition::SampleHold(_), "in") => Some((PortId::FIRST, SignalDomain::Control)),
            (NodeDefinition::SampleHold(_), "trig") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            (NodeDefinition::ClockDivider(_), "clock") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::ClockDivider(_), "reset") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            (NodeDefinition::Attenuverter(_), "in") => Some((PortId::FIRST, SignalDomain::Control)),
            (
                NodeDefinition::Euclidean(_)
                | NodeDefinition::RandomGates(_)
                | NodeDefinition::TuringMachine(_),
                "clock",
            ) => Some((PortId::FIRST, SignalDomain::Control)),
            (NodeDefinition::KineticModulator(_), "trigger") => {
                Some((PortId::FIRST, SignalDomain::Control))
            }
            (NodeDefinition::KineticModulator(_), "duration_cv") => {
                Some((PortId::new(1), SignalDomain::Control))
            }
            (
                NodeDefinition::EnvelopeFollower(_)
                | NodeDefinition::BeatDetector(_)
                | NodeDefinition::PitchTracker(_),
                "in",
            ) => Some((PortId::FIRST, SignalDomain::Audio)),
            (NodeDefinition::Script(script), port)
                if script.domain() == perty_project::scripts::ScriptDomain::Control =>
            {
                ["in1", "in2", "in3", "in4"]
                    .iter()
                    .position(|name| *name == port)
                    .map(|idx| (PortId::new(idx as u16), SignalDomain::Control))
            }
            _ => None,
        },
        _ => None,
    }
}
