//! Canonical Mod Grid authoring definitions with local checks and root traversal.
//! A checked local shape is not a complete document census or an admitted source.

use std::collections::{BTreeMap, BTreeSet};

use perty_core::midi::MidiCcNumber;
use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use crate::{
    automation::AbsoluteTarget,
    document::{AudioTap, MidiChannelSelection, TapPosition},
    graph::{GraphEndpoint, NodeDefinition},
    identity::{EdgeId, EntityOrdinal, GraphId, NodeId, PersistentId, TrackId},
    sampling::UnitValue,
    schema::required_option,
    timeline::RelativeTarget,
    values::{PortKey, ProjectColor, ValueError, scalar},
};

/// The destination defines the unit: e.g. semitones or normalized gain delta.
/// This is not a resolved control value and does not imply a clamping policy.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct TargetRelativeDepth(f32);
impl TargetRelativeDepth {
    pub const fn as_f32(self) -> f32 {
        self.0
    }
}
impl TryFrom<f32> for TargetRelativeDepth {
    type Error = ValueError;
    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if !value.is_finite() {
            return Err(ValueError::Scalar);
        }
        Ok(Self(value))
    }
}
impl PartialEq for TargetRelativeDepth {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}
impl Eq for TargetRelativeDepth {}
impl<'de> Deserialize<'de> for TargetRelativeDepth {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(scalar(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModGridScope {
    Global,
    Track,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModTransportSource {
    BeatPhase,
    BarPhase,
    Tempo,
    PositionBeats,
}
/// Reuse the canonical automation vocabularies without inventing another key law.
/// Relative storage currently admits only ThisTrackPerformanceMix/ThisTrackPitch.
/// Resolution, instrument-track host checks and descriptor availability belong
/// to the shared root/compiler boundary; this definition publishes no resolver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModGridTarget {
    Absolute(AbsoluteTarget),
    Relative(RelativeTarget),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModGridAudioTap {
    /// Follow the referenced track's current instrument to that source channel.
    /// This is never the track's separate performance-mix contribution. Resolve
    /// the binding against the captured root; an absent source must refuse.
    TrackSourceChannel {
        track: TrackId,
        position: TapPosition,
    },
    /// A concrete channel/bus signal point, independent of graph assignments.
    /// V1 Master conversion must resolve the actual master BusId and qualify a
    /// position against its post-effects/click, pre-volume delayed signal.
    /// No position here is a qualified V1 mapping merely by sharing a name.
    Point(AudioTap),
}
/// Externally tagged so nested numeric lexemes reach their checked types intact.
/// Module storage is not a claim that every retained kind can execute in a grid.
/// Control Script/ModMatrix references are checked within their containing grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModGridConfig {
    Module {
        definition: Box<NodeDefinition>,
    },
    Macro {
        name: String,
        value: UnitValue,
    },
    Transport {
        source: ModTransportSource,
    },
    MidiCc {
        cc: MidiCcNumber,
        channel: MidiChannelSelection,
    },
    AudioTap {
        source: ModGridAudioTap,
    },
    Target {
        target: ModGridTarget,
        amount: TargetRelativeDepth,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModGridNode {
    pub id: NodeId,
    pub description: String,
    pub config: ModGridConfig,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModGridEdge {
    pub id: EdgeId,
    pub from: GraphEndpoint,
    pub to: GraphEndpoint,
}

/// Boundary input. GraphLayout owns node positions separately; this is DSP intent.
/// Root pool, node, cable and assignment sequences retain authored order.
/// Track-scope repeats request distinct invocations; Global assignments are dormant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModGridCandidate {
    pub id: GraphId,
    pub name: String,
    pub description: String,
    #[serde(deserialize_with = "required_option")]
    pub color: Option<ProjectColor>,
    pub scope: ModGridScope,
    /// In Track scope, every reference requests one invocation, including repeats.
    pub assigned_tracks: Vec<TrackId>,
    /// Construction and Target visitation order, independent of opaque IDs.
    pub nodes: Vec<ModGridNode>,
    /// Cable/injection sequence; the runtime scheduler still needs its own law.
    pub edges: Vec<ModGridEdge>,
}

/// Locally consistent authoring data, preserving authored sequence order.
/// External references and allocation history still require the full root census
/// before publication. Hosted Script is restricted to the Control domain.
/// Runtime admission remains the responsibility of each compiler.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct ModGridDefinition(ModGridCandidate);
impl ModGridDefinition {
    pub fn module_definitions(&self) -> impl Iterator<Item = (NodeId, &NodeDefinition)> {
        self.0.nodes.iter().filter_map(|node| match &node.config {
            ModGridConfig::Module { definition, .. } => Some((node.id, definition.as_ref())),
            _ => None,
        })
    }
    pub(crate) fn module_definitions_mut(
        &mut self,
    ) -> impl Iterator<Item = (NodeId, &mut NodeDefinition)> {
        self.0
            .nodes
            .iter_mut()
            .filter_map(|node| match &mut node.config {
                ModGridConfig::Module { definition, .. } => Some((node.id, definition.as_mut())),
                _ => None,
            })
    }
    pub(crate) fn for_each_script_mut<E>(
        &mut self,
        visit: &mut impl FnMut(NodeId, &mut crate::scripts::ScriptDefinition) -> Result<(), E>,
    ) -> Result<(), E> {
        for node in &mut self.0.nodes {
            if let ModGridConfig::Module { definition, .. } = &mut node.config {
                definition.for_each_script_mut(node.id, visit)?;
            }
        }
        Ok(())
    }
    pub const fn data(&self) -> &ModGridCandidate {
        &self.0
    }
    pub fn candidate(&self) -> ModGridCandidate {
        self.0.clone()
    }
}
impl ModGridDefinition {
    pub(crate) fn walk(&self, walk: &mut crate::document::DocumentWalk) {
        use crate::{
            document::AudioTapOwner,
            identity_table::{EntityIdentity, EntityOwner},
        };
        let data = self.data();
        walk.root(data.id);
        for &track in &data.assigned_tracks {
            walk.reference(track, "mod_grid.assigned_track");
        }
        for node in &data.nodes {
            if let ModGridConfig::Module { definition } = &node.config {
                walk.within(node.id, |walk| {
                    definition.walk_in_mod_grid(node.id, data.id, walk);
                });
            } else {
                walk.owned(node.id, data.id);
            }
            match &node.config {
                ModGridConfig::Module { .. }
                | ModGridConfig::Macro { .. }
                | ModGridConfig::Transport { .. }
                | ModGridConfig::MidiCc { .. } => {}
                ModGridConfig::AudioTap { source } => match source {
                    ModGridAudioTap::TrackSourceChannel { track, position: _ } => {
                        walk.reference(*track, "mod_grid.tap.track")
                    }
                    ModGridAudioTap::Point(AudioTap { owner, position: _ }) => match owner {
                        AudioTapOwner::Channel(id) => walk.reference(*id, "mod_grid.tap.channel"),
                        AudioTapOwner::Bus(id) => walk.reference(*id, "mod_grid.tap.bus"),
                    },
                },
                ModGridConfig::Target { target, amount: _ } => match target {
                    ModGridTarget::Absolute(target) => target.owner.walk(walk),
                    ModGridTarget::Relative(relative) => match relative {
                        RelativeTarget::Node { slot, parameter: _ } => {
                            walk.reference(*slot, "mod_grid.target.slot")
                        }
                        RelativeTarget::ThisTrackPerformanceMix(_)
                        | RelativeTarget::ThisTrackPitch
                        | RelativeTarget::ThisSourceChannelMix(_)
                        | RelativeTarget::ThisSourceInstanceTrim
                        | RelativeTarget::ThisSourcePatchTrim
                        | RelativeTarget::ThisTarget(_) => {}
                    },
                },
            }
        }
        let owner = EntityOwner::Entity(EntityIdentity::of(data.id));
        for edge in &data.edges {
            walk.owned(edge.id, data.id);
            walk.owned_reference(edge.from.node, owner, "mod_grid.edge.from");
            walk.owned_reference(edge.to.node, owner, "mod_grid.edge.to");
        }
    }
}
impl<'de> Deserialize<'de> for ModGridDefinition {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(ModGridCandidate::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}
impl TryFrom<ModGridCandidate> for ModGridDefinition {
    type Error = ModGridDataError;
    fn try_from(value: ModGridCandidate) -> Result<Self, Self::Error> {
        let mut identities = BTreeSet::from([value.id.ordinal()]);
        for node in &value.nodes {
            validate_node_context(node)?;
        }
        for ordinal in value
            .nodes
            .iter()
            .map(|node| node.id.ordinal())
            .chain(value.edges.iter().map(|edge| edge.id.ordinal()))
        {
            if !identities.insert(ordinal) {
                return Err(ModGridDataError::DuplicateIdentity(ordinal));
            }
        }
        let nodes: BTreeMap<_, _> = value.nodes.iter().map(|node| (node.id, node)).collect();
        let mut inputs = BTreeSet::new();
        for edge in &value.edges {
            let source = nodes
                .get(&edge.from.node)
                .ok_or(ModGridDataError::MissingEndpoint {
                    edge: edge.id,
                    node: edge.from.node,
                })?;
            let target = nodes
                .get(&edge.to.node)
                .ok_or(ModGridDataError::MissingEndpoint {
                    edge: edge.id,
                    node: edge.to.node,
                })?;
            let source_valid = match &source.config {
                ModGridConfig::Module { .. } => true,
                ModGridConfig::Macro { .. }
                | ModGridConfig::Transport { .. }
                | ModGridConfig::MidiCc { .. }
                | ModGridConfig::AudioTap { .. } => edge.from.port.as_str() == "out",
                ModGridConfig::Target { .. } => false,
            };
            let target_valid = match &target.config {
                ModGridConfig::Module { .. } => true,
                ModGridConfig::Target { .. } => edge.to.port.as_str() == "in",
                ModGridConfig::Macro { .. }
                | ModGridConfig::Transport { .. }
                | ModGridConfig::MidiCc { .. }
                | ModGridConfig::AudioTap { .. } => false,
            };
            if !source_valid {
                return Err(ModGridDataError::SourcePort {
                    edge: edge.id,
                    node: source.id,
                    port: edge.from.port.clone(),
                });
            }
            if !target_valid {
                return Err(ModGridDataError::TargetPort {
                    edge: edge.id,
                    node: target.id,
                    port: edge.to.port.clone(),
                });
            }
            if !inputs.insert((&edge.to.node, &edge.to.port)) {
                return Err(ModGridDataError::RepeatedInput {
                    node: edge.to.node,
                    port: edge.to.port.clone(),
                });
            }
        }
        Ok(Self(value))
    }
}

fn validate_node_context(node: &ModGridNode) -> Result<(), ModGridDataError> {
    if let ModGridConfig::Target {
        target: ModGridTarget::Relative(relative),
        ..
    } = &node.config
    {
        match relative {
            RelativeTarget::ThisTrackPerformanceMix(_) | RelativeTarget::ThisTrackPitch => {}
            RelativeTarget::ThisSourceChannelMix(_)
            | RelativeTarget::ThisSourceInstanceTrim
            | RelativeTarget::ThisSourcePatchTrim
            | RelativeTarget::Node { .. }
            | RelativeTarget::ThisTarget(_) => {
                return Err(ModGridDataError::RelativeContext { node: node.id });
            }
        }
    }
    if let ModGridConfig::Module { definition, .. } = &node.config {
        let kind = match definition.as_ref() {
            NodeDefinition::Script(script) => (script.domain()
                != crate::scripts::ScriptDomain::Control)
                .then_some(HostedReferenceKind::Script),
            NodeDefinition::ModMatrix(_) => None,
            NodeDefinition::Oscillator(_)
            | NodeDefinition::Amplifier(_)
            | NodeDefinition::Sampler(_)
            | NodeDefinition::AudioInput(_)
            | NodeDefinition::Chorus(_)
            | NodeDefinition::Compressor(_)
            | NodeDefinition::Delay(_)
            | NodeDefinition::Waveshaper(_)
            | NodeDefinition::Phaser(_)
            | NodeDefinition::Univibe(_)
            | NodeDefinition::Flanger(_)
            | NodeDefinition::EnsembleChorus(_)
            | NodeDefinition::TransientShaper(_)
            | NodeDefinition::CrossoverSplitter(_)
            | NodeDefinition::FrequencyShifter(_)
            | NodeDefinition::ModalResonator(_)
            | NodeDefinition::BbdDelay(_)
            | NodeDefinition::ReverseGateReverb(_)
            | NodeDefinition::GranularFx(_)
            | NodeDefinition::ShimmerReverb(_)
            | NodeDefinition::Vocoder(_)
            | NodeDefinition::SubOscillator(_)
            | NodeDefinition::AdditiveOsc(_)
            | NodeDefinition::AmFormant(_)
            | NodeDefinition::MechanicalNoise(_)
            | NodeDefinition::RingMod(_)
            | NodeDefinition::LadderFilter(_)
            | NodeDefinition::FormantFilter(_)
            | NodeDefinition::CombFilter(_)
            | NodeDefinition::BodyResonance(_)
            | NodeDefinition::EnvelopeFollower(_)
            | NodeDefinition::DriftGenerator(_)
            | NodeDefinition::BeatDetector(_)
            | NodeDefinition::ChaoticOsc(_)
            | NodeDefinition::Convolver(_)
            | NodeDefinition::Euclidean(_)
            | NodeDefinition::Fof(_)
            | NodeDefinition::FmSynth(_)
            | NodeDefinition::Fooglers(_)
            | NodeDefinition::FractalOsc(_)
            | NodeDefinition::GranularOsc(_)
            | NodeDefinition::KeyboardPanner(_)
            | NodeDefinition::KineticModulator(_)
            | NodeDefinition::LaSynth(_)
            | NodeDefinition::MathOscillator(_)
            | NodeDefinition::PadSynth(_)
            | NodeDefinition::PhaseVocoder(_)
            | NodeDefinition::PitchTracker(_)
            | NodeDefinition::RandomGates(_)
            | NodeDefinition::SidOscillator(_)
            | NodeDefinition::SpatialPanner(_)
            | NodeDefinition::SpectralBlur(_)
            | NodeDefinition::TuringMachine(_)
            | NodeDefinition::VectorMixer(_)
            | NodeDefinition::VocalTract(_)
            | NodeDefinition::VoiceSynth(_)
            | NodeDefinition::MidSide(_)
            | NodeDefinition::TiltEq(_)
            | NodeDefinition::AudioUtility(_)
            | NodeDefinition::NoiseGate(_)
            | NodeDefinition::SlewLimiter(_)
            | NodeDefinition::SampleHold(_)
            | NodeDefinition::ClockDivider(_)
            | NodeDefinition::Attenuverter(_)
            | NodeDefinition::Distortion(_)
            | NodeDefinition::Envelope(_)
            | NodeDefinition::Eq(_)
            | NodeDefinition::Filter(_)
            | NodeDefinition::Lfo(_)
            | NodeDefinition::Limiter(_)
            | NodeDefinition::Mixer(_)
            | NodeDefinition::Mseg(_)
            | NodeDefinition::Noise(_)
            | NodeDefinition::Reverb(_)
            | NodeDefinition::StereoOutput(_)
            | NodeDefinition::LevelMeter(_)
            | NodeDefinition::Oscilloscope(_)
            | NodeDefinition::SignalMonitor(_)
            | NodeDefinition::SpectrumAnalyzer(_)
            | NodeDefinition::WavetableOscillator(_) => None,
        };
        if let Some(kind) = kind {
            return Err(ModGridDataError::HostedReferences {
                node: node.id,
                kind,
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedReferenceKind {
    Script,
    ModMatrix,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModGridDataError {
    #[error(
        "Mod Grid target node {node} uses relative clip context without a Mod Grid binding law"
    )]
    RelativeContext { node: NodeId },
    #[error("Mod Grid node {node} hosts an unsupported {kind:?} context")]
    HostedReferences {
        node: NodeId,
        kind: HostedReferenceKind,
    },
    #[error("Mod Grid repeats locally declared ordinal {0:?}")]
    DuplicateIdentity(EntityOrdinal),
    #[error("Mod Grid edge {edge} references absent node {node}")]
    MissingEndpoint { edge: EdgeId, node: NodeId },
    #[error("Mod Grid edge {edge} reads invalid source port {node}.{port:?}")]
    SourcePort {
        edge: EdgeId,
        node: NodeId,
        port: PortKey,
    },
    #[error("Mod Grid edge {edge} writes invalid target port {node}.{port:?}")]
    TargetPort {
        edge: EdgeId,
        node: NodeId,
        port: PortKey,
    },
    #[error("Mod Grid input {node}.{port:?} has more than one binding")]
    RepeatedInput { node: NodeId, port: PortKey },
}

/// Returns the user-facing name of a YAMS [`perty_script::compile::SourceInput`] if it cannot be
/// read by a Control Script hosted inside a Mod Grid (which runs at global/track scope with no
/// voice note context).
///
/// Single owner shared by Mod Grid lowering (`perty-render`) and the inline Mod Grid script
/// editor (`pertylizer-studio`).
#[must_use]
pub fn unsupported_script_input(
    input: &perty_script::compile::SourceInput,
) -> Option<&'static str> {
    use perty_script::{compile::SourceInput, symbols};
    match input {
        SourceInput::LocalParam(_) | SourceInput::ControlIn(_) => None,
        SourceInput::Macro(mac) => match mac {
            symbols::Macro::Velocity => Some("velocity (needs a voice note)"),
            symbols::Macro::Note => Some("note (needs a voice note)"),
            symbols::Macro::PolyAt => Some("poly_at (needs a voice note)"),
            symbols::Macro::ModWheel | symbols::Macro::Aftertouch | symbols::Macro::PitchBend => {
                None
            }
        },
        SourceInput::Context(ctx) => match ctx {
            symbols::Context::Gate => Some("gate (needs a voice note)"),
            symbols::Context::GateOn => Some("gate_on (needs a voice note)"),
            symbols::Context::Age => Some("age (needs a voice note)"),
            symbols::Context::NoteHz => Some("note_hz (needs a voice note)"),
            symbols::Context::Beat
            | symbols::Context::BarPhase
            | symbols::Context::Tempo
            | symbols::Context::Cr
            | symbols::Context::Sr
            | symbols::Context::Playing
            | symbols::Context::FirstSample => None,
        },
        SourceInput::AudioIn(_) => Some("audio inputs (Control Scripts only read in1..in4)"),
        SourceInput::Module { .. } => {
            Some("named module references (wire inputs via in1..in4 instead)")
        }
        SourceInput::NoteField(_) | SourceInput::NoteInput(_) => {
            Some("note-grid fields (needs a Note Grid)")
        }
    }
}
