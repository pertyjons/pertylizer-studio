//! Direct voice socket checks shared by authoring and native lowering.
use super::*;
use perty_project::{
    graph::{GraphEndpoint, GraphNode},
    voice_signals::{ControlMixers, control_mixers, control_mixers_with_edge},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn mixed_amplifier_inputs<'a>(ports: impl Iterator<Item = &'a str>) -> bool {
    let mut mono = false;
    let mut stereo = false;
    for port in ports {
        match port {
            "in" => mono = true,
            "in_l" | "in_r" => stereo = true,
            _ => {}
        }
    }
    mono && stereo
}

pub(super) fn transport(source: &GraphNode, mixers: &impl ControlMixers) -> SignalDomain {
    if mixers.drives_control(source) {
        SignalDomain::Control
    } else {
        SignalDomain::Audio
    }
}

/// Off-thread preflight over a voice graph. Checks local cable compatibility,
/// including other edges affected by a mixer changing domain. Full compilation
/// still owns activation, resource limits and executable node support.
pub struct VoiceCables<'a> {
    graph: &'a GraphDefinition,
    nodes: BTreeMap<NodeId, &'a GraphNode>,
    mixers: BTreeSet<NodeId>,
}

impl<'a> VoiceCables<'a> {
    #[must_use]
    pub fn new(graph: &'a GraphDefinition) -> Self {
        Self {
            graph,
            nodes: graph.nodes.iter().map(|n| (n.id, n)).collect(),
            mixers: control_mixers(graph),
        }
    }

    fn accepts(&self, from: &GraphEndpoint, to: &GraphEndpoint, mixers: &BTreeSet<NodeId>) -> bool {
        let (Some(source), Some(target)) = (self.nodes.get(&from.node), self.nodes.get(&to.node))
        else {
            return false;
        };
        if matches!(source.definition, NodeDefinition::StereoOutput(_))
            || (authored_outlet(&source.definition, from.port.as_str()).is_none()
                && scripts::output_side(&source.definition, from.port.as_str()).is_none())
        {
            return false;
        }
        let domain = transport(source, mixers);
        let port = to.port.as_str();
        // A channel is never lost by accident (ADR-0080).
        if scripts::is_stereo_output_port(&source.definition, from.port.as_str())
            && !scripts::takes_stereo(&target.definition, port)
        {
            return false;
        }
        match &target.definition {
            NodeDefinition::Script(script) => {
                scripts::validate_script_input_port(script, port, domain)
            }
            _ => input(target, port, domain, mixers).is_some(),
        }
    }

    /// Check declared endpoints on this graph. An input takes several cables, and a cable
    /// may close a circle. Retained unrelated edges do not block an edit.
    #[must_use]
    pub fn compatible(&self, from: &GraphEndpoint, to: &GraphEndpoint) -> bool {
        let Some(target) = self.nodes.get(&to.node) else {
            return false;
        };
        if matches!(target.definition, NodeDefinition::Amplifier(_))
            && mixed_amplifier_inputs(
                self.graph
                    .edges
                    .iter()
                    .filter(|e| e.to.node == to.node)
                    .map(|e| e.to.port.as_str())
                    .chain(std::iter::once(to.port.as_str())),
            )
        {
            return false;
        }
        if !matches!(target.definition, NodeDefinition::Mixer(_)) {
            return self.accepts(from, to, &self.mixers);
        }
        // The cable can change what a mixer carries, and so what the mixers after it do.
        let candidate = &control_mixers_with_edge(self.graph, from.node, to.node);
        if !self.accepts(from, to, candidate) {
            return false;
        }
        let affected =
            |node| node == to.node || self.mixers.contains(&node) != candidate.contains(&node);
        if self
            .graph
            .output
            .as_ref()
            .is_some_and(|out| affected(out.node) && candidate.contains(&out.node))
        {
            return false;
        }
        self.graph
            .edges
            .iter()
            .filter(|e| affected(e.from.node) || affected(e.to.node))
            .all(|e| self.accepts(&e.from, &e.to, candidate))
    }
}

pub(super) fn input(
    target: &GraphNode,
    name: &str,
    domain: SignalDomain,
    mixers: &impl ControlMixers,
) -> Option<PortId> {
    let port = match (&target.definition, name, domain) {
        (NodeDefinition::Amplifier(_), "cv", SignalDomain::Control) => {
            perty_engine::node::AMPLIFIER_CONTROL
        }
        (NodeDefinition::Amplifier(_), "in_l", SignalDomain::Audio) => {
            perty_engine::node::AMPLIFIER_IN_L
        }
        (NodeDefinition::Amplifier(_), "in_r", SignalDomain::Audio) => {
            perty_engine::node::AMPLIFIER_IN_R
        }
        (
            NodeDefinition::PadSynth(_)
            | NodeDefinition::FmSynth(_)
            | NodeDefinition::SubOscillator(_)
            | NodeDefinition::AmFormant(_),
            "pitch_cv",
            SignalDomain::Control,
        ) => PortId::new(0),
        (NodeDefinition::FmSynth(_), "index_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::FmSynth(_), "feedback_cv", SignalDomain::Control) => PortId::new(2),
        (
            NodeDefinition::SubOscillator(_) | NodeDefinition::MechanicalNoise(_),
            "level_cv",
            SignalDomain::Control,
        ) => PortId::new(1),
        (NodeDefinition::WavetableOscillator(_), "fm", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::WavetableOscillator(_), "pos_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::Mseg(_), "gate", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::Mseg(_), "trigger", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::Noise(_), "level_cv", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::Mixer(_), "in1", SignalDomain::Audio) => PortId::new(0),
        (NodeDefinition::Mixer(_), "in2", SignalDomain::Audio) => PortId::new(1),
        (NodeDefinition::Mixer(_), "in3", SignalDomain::Audio) => PortId::new(2),
        (NodeDefinition::Mixer(_), "in4", SignalDomain::Audio) => PortId::new(3),
        (NodeDefinition::Mixer(_), "in5", SignalDomain::Audio) => PortId::new(4),
        (NodeDefinition::Mixer(_), "in6", SignalDomain::Audio) => PortId::new(5),
        (NodeDefinition::Mixer(_), "in7", SignalDomain::Audio) => PortId::new(6),
        (NodeDefinition::Mixer(_), "in8", SignalDomain::Audio) => PortId::new(7),
        (NodeDefinition::AdditiveOsc(_), "freq_cv", SignalDomain::Control) => PortId::new(0),
        (
            NodeDefinition::AmFormant(_) | NodeDefinition::FormantFilter(_),
            "vowel_cv",
            SignalDomain::Control,
        ) => PortId::new(1),
        (NodeDefinition::MechanicalNoise(_), "trigger", SignalDomain::Control) => PortId::new(0),
        (
            NodeDefinition::RingMod(_)
            | NodeDefinition::LadderFilter(_)
            | NodeDefinition::FormantFilter(_)
            | NodeDefinition::CombFilter(_)
            | NodeDefinition::BodyResonance(_)
            | NodeDefinition::EnvelopeFollower(_)
            | NodeDefinition::Filter(_)
            | NodeDefinition::Amplifier(_)
            | NodeDefinition::StereoOutput(_),
            "in",
            SignalDomain::Audio,
        ) => PortId::new(0),
        (NodeDefinition::StereoOutput(_), "in_l", SignalDomain::Audio) => PortId::new(1),
        (NodeDefinition::StereoOutput(_), "in_r", SignalDomain::Audio) => PortId::new(2),
        (NodeDefinition::RingMod(_), "freq_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::VectorMixer(_), "in_a", SignalDomain::Audio) => PortId::new(0),
        (NodeDefinition::VectorMixer(_), "in_b", SignalDomain::Audio) => PortId::new(1),
        (NodeDefinition::VectorMixer(_), "in_c", SignalDomain::Audio) => PortId::new(2),
        (NodeDefinition::VectorMixer(_), "in_d", SignalDomain::Audio) => PortId::new(3),
        (NodeDefinition::VectorMixer(_), "x_cv", SignalDomain::Control) => PortId::new(4),
        (NodeDefinition::VectorMixer(_), "y_cv", SignalDomain::Control) => PortId::new(5),
        (
            NodeDefinition::LadderFilter(_) | NodeDefinition::Filter(_),
            "cutoff_cv",
            SignalDomain::Control,
        ) => PortId::new(1),
        (NodeDefinition::Filter(_), "res_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::CombFilter(_), "pitch_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::CombFilter(_), "feedback_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::CombFilter(_), "damp_cv", SignalDomain::Control) => PortId::new(3),
        (NodeDefinition::Fooglers(_) | NodeDefinition::LaSynth(_), "in", SignalDomain::Audio) => {
            PortId::FIRST
        }
        (NodeDefinition::KineticModulator(_), "trigger", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::KineticModulator(_), "duration_cv", SignalDomain::Control) => {
            PortId::new(1)
        }
        (NodeDefinition::ChaoticOsc(_), "reset", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::ChaoticOsc(_), "rate_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::MathOscillator(_), "fm", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::MathOscillator(_), "param_a", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::MathOscillator(_), "param_b", SignalDomain::Control) => PortId::new(2),
        (
            NodeDefinition::BeatDetector(_) | NodeDefinition::PitchTracker(_),
            "in",
            SignalDomain::Audio,
        ) => PortId::FIRST,
        (NodeDefinition::KeyboardPanner(_), "in", SignalDomain::Audio) => PortId::FIRST,
        (NodeDefinition::FractalOsc(_), "freq_cv", SignalDomain::Control) => PortId::FIRST,
        (
            NodeDefinition::Euclidean(_)
            | NodeDefinition::RandomGates(_)
            | NodeDefinition::TuringMachine(_),
            "clock",
            SignalDomain::Control,
        ) => PortId::FIRST,
        (NodeDefinition::GranularOsc(_), "pitch_cv", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::GranularOsc(_), "pos_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::GranularOsc(_), "density_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::VocalTract(_), "tongue_cv", SignalDomain::Control) => PortId::new(0),
        (NodeDefinition::VocalTract(_), "lips_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::VocalTract(_), "nasality_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::SpatialPanner(_), "in", SignalDomain::Audio) => PortId::new(0),
        (NodeDefinition::SpatialPanner(_), "x_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::SpatialPanner(_), "y_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::SpatialPanner(_), "z_cv", SignalDomain::Control) => PortId::new(3),
        (NodeDefinition::SpatialPanner(_), "distance_cv", SignalDomain::Control) => PortId::new(4),
        (NodeDefinition::Fof(_), "pitch_cv", SignalDomain::Control) => PortId::new(0),
        (NodeDefinition::Fof(_), "vowel_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::Fof(_), "breath_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::VoiceSynth(_), "pitch_cv", SignalDomain::Control) => PortId::new(0),
        (NodeDefinition::VoiceSynth(_), "vowel_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::VoiceSynth(_), "breath_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::SidOscillator(_), "fm", SignalDomain::Control) => PortId::new(0),
        (NodeDefinition::SidOscillator(_), "pwm", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::SidOscillator(_), "sync", SignalDomain::Audio) => PortId::new(2),
        (NodeDefinition::SidOscillator(_), "ring", SignalDomain::Audio) => PortId::new(3),
        (NodeDefinition::SidOscillator(_), "test", SignalDomain::Control) => PortId::new(4),
        (NodeDefinition::Oscillator(_), "fm", SignalDomain::Control) => PortId::new(0),
        (NodeDefinition::Oscillator(_), "pm", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::Oscillator(_), "pwm", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::Oscillator(_), "cross_mod", SignalDomain::Control) => PortId::new(3),
        (NodeDefinition::Oscillator(_), "sync", SignalDomain::Audio) => PortId::new(4),
        (NodeDefinition::DriftGenerator(_), "rate_cv", SignalDomain::Control) => PortId::new(0),
        (NodeDefinition::Lfo(_), "retrigger", SignalDomain::Control) => PortId::new(0),
        (NodeDefinition::Lfo(_), "rate_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::SlewLimiter(_), "in", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::SlewLimiter(_), "rise_cv", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::SlewLimiter(_), "fall_cv", SignalDomain::Control) => PortId::new(2),
        (NodeDefinition::SampleHold(_), "in", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::SampleHold(_), "trig", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::ClockDivider(_), "clock", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::ClockDivider(_), "reset", SignalDomain::Control) => PortId::new(1),
        (NodeDefinition::Attenuverter(_), "in", SignalDomain::Control) => PortId::FIRST,
        (NodeDefinition::SignalMonitor(_), "in", SignalDomain::Audio) => PortId::FIRST,
        _ => oscillator_audio_modulation_port(&target.definition, name, domain).or_else(|| {
            control_mixer_input_port(&target.definition, target.id, name, domain, mixers)
        })?,
    };
    Some(port)
}
