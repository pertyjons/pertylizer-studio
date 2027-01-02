//! Closed authored graph configurations. No prepared buffers or runtime programs.
//!
//! This initial vocabulary is not the complete retained 10A catalog. No native
//! project reader or canonical renderer is enabled by these data definitions.

use perty_core::{
    oscillator::{AntiAliasMode, FmMode, Waveform},
    sampler::{PlayDirection, SamplerPlayMode},
};
use serde::{Deserialize, Serialize};

use crate::{
    document::{DetectorSource, DocumentError, DocumentWalk},
    identity::{EdgeId, GraphId, NodeId, PersistentId, SampleId, SampleMapId},
    identity_table::{EntityIdentity, EntityOwner},
    native::{GranularSource, IrSource, WavetableSource},
    sampling::UnitValue,
    schema::required_option,
    values::{
        AuthoredCents, BipolarAmount, Frequency, GlideTime, LinearGain, Pan, PortKey, Transpose,
        UnisonVoiceCount,
    },
};

/// Structural graph location; ordered containers carry a separate node order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DspGraphRole {
    Patch,
    Channel,
    Master,
    Return,
}

/// Candidate DTO fields are intentionally writable. Only ProjectDocument's
/// complete validation turns this and its cross-section references into a snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OscillatorDefinition {
    pub waveform: Waveform,
    pub frequency: Frequency,
    pub detune: AuthoredCents,
    pub octave: Transpose,
    pub pulse_width: UnitValue,
    pub level: LinearGain,
    pub phase: UnitValue,
    pub fm_mode: FmMode,
    pub fm_amount: BipolarAmount,
    pub unison_voices: UnisonVoiceCount,
    pub unison_detune: AuthoredCents,
    pub unison_spread: UnitValue,
    pub unison_phase_random: UnitValue,
    pub cross_mod_amount: UnitValue,
    pub anti_alias: AntiAliasMode,
    pub glide_time: GlideTime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmplifierDefinition {
    pub level: LinearGain,
    pub pan: Pan,
    pub cv_bipolar: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SamplerDefinition {
    pub map: SampleMapId,
    pub pitch_tracking: bool,
    pub level: LinearGain,
    pub play_mode: SamplerPlayMode,
    pub direction: PlayDirection,
    pub velocity_sensitivity: UnitValue,
    pub fine_tune: AuthoredCents,
    pub start_offset: UnitValue,
}

/// Externally tagged so JSON scalar text reaches strict numeric decoders intact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeDefinition {
    LevelMeter(crate::native::LevelMeterDefinition),
    Oscilloscope(crate::native::OscilloscopeDefinition),
    SignalMonitor(crate::native::SignalMonitorDefinition),
    SpectrumAnalyzer(crate::native::SpectrumAnalyzerDefinition),

    Script(crate::scripts::ScriptDefinition),
    Oscillator(OscillatorDefinition),
    Amplifier(AmplifierDefinition),
    Sampler(SamplerDefinition),
    ModMatrix(Box<crate::mod_matrix::ModMatrixDefinition>),
    AudioInput(crate::native::AudioInputDefinition),
    AudioUtility(crate::native::AudioUtilityDefinition),
    Chorus(crate::native::ChorusDefinition),
    Compressor(crate::native::CompressorDefinition),
    NoiseGate(crate::native::NoiseGateDefinition),
    SlewLimiter(crate::native::SlewLimiterDefinition),
    SampleHold(crate::native::SampleHoldDefinition),
    ClockDivider(crate::native::ClockDividerDefinition),
    Attenuverter(crate::native::AttenuverterDefinition),
    Delay(crate::native::DelayDefinition),
    Waveshaper(crate::native::WaveshaperDefinition),
    Phaser(crate::native::PhaserDefinition),
    Univibe(crate::native::UnivibeDefinition),
    Flanger(crate::native::FlangerDefinition),
    EnsembleChorus(crate::native::EnsembleChorusDefinition),
    TransientShaper(crate::native::TransientShaperDefinition),
    CrossoverSplitter(crate::native::CrossoverSplitterDefinition),
    FrequencyShifter(crate::native::FrequencyShifterDefinition),
    ModalResonator(crate::native::ModalResonatorDefinition),
    BbdDelay(crate::native::BbdDelayDefinition),
    ReverseGateReverb(crate::native::ReverseGateReverbDefinition),
    GranularFx(crate::native::GranularFxDefinition),
    ShimmerReverb(crate::native::ShimmerReverbDefinition),
    Vocoder(crate::native::VocoderDefinition),
    SubOscillator(crate::native::SubOscillatorDefinition),
    AdditiveOsc(crate::native::AdditiveOscDefinition),
    AmFormant(crate::native::AmFormantDefinition),
    MechanicalNoise(crate::native::MechanicalNoiseDefinition),
    RingMod(crate::native::RingModDefinition),
    LadderFilter(crate::native::LadderFilterDefinition),
    FormantFilter(crate::native::FormantFilterDefinition),
    CombFilter(crate::native::CombFilterDefinition),
    BodyResonance(crate::native::BodyResonanceDefinition),
    EnvelopeFollower(crate::native::EnvelopeFollowerDefinition),
    DriftGenerator(crate::native::DriftGeneratorDefinition),
    BeatDetector(crate::native::BeatDetectorDefinition),
    ChaoticOsc(crate::native::ChaoticOscDefinition),
    Convolver(crate::native::ConvolverDefinition),
    Euclidean(crate::native::EuclideanDefinition),
    Fof(crate::native::FofDefinition),
    FmSynth(crate::native::FmSynthDefinition),
    Fooglers(crate::native::FooglersDefinition),
    FractalOsc(crate::native::FractalOscDefinition),
    GranularOsc(crate::native::GranularOscDefinition),
    KeyboardPanner(crate::native::KeyboardPannerDefinition),
    KineticModulator(crate::native::KineticModulatorDefinition),
    LaSynth(crate::native::LaSynthDefinition),
    MathOscillator(crate::native::MathOscillatorDefinition),
    PadSynth(crate::native::PadSynthDefinition),
    PhaseVocoder(crate::native::PhaseVocoderDefinition),
    PitchTracker(crate::native::PitchTrackerDefinition),
    RandomGates(crate::native::RandomGatesDefinition),
    SidOscillator(crate::native::SidOscillatorDefinition),
    SpatialPanner(crate::native::SpatialPannerDefinition),
    SpectralBlur(crate::native::SpectralBlurDefinition),
    TuringMachine(crate::native::TuringMachineDefinition),
    VectorMixer(crate::native::VectorMixerDefinition),
    VocalTract(crate::native::VocalTractDefinition),
    VoiceSynth(crate::native::VoiceSynthDefinition),
    MidSide(crate::native::MidSideDefinition),
    TiltEq(crate::native::TiltEqDefinition),
    Distortion(crate::native::DistortionDefinition),
    Envelope(crate::native::EnvelopeDefinition),
    Eq(crate::native::EqDefinition),
    Filter(crate::native::FilterDefinition),
    Lfo(crate::native::LfoDefinition),
    Limiter(crate::native::LimiterDefinition),
    Mixer(crate::native::MixerDefinition),
    Mseg(crate::native::MsegDefinition),
    Noise(crate::native::NoiseDefinition),
    Reverb(crate::native::ReverbDefinition),
    StereoOutput(crate::native::StereoOutputDefinition),
    WavetableOscillator(crate::native::WavetableOscillatorDefinition),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphNode {
    pub id: NodeId,
    pub description: String,
    pub definition: NodeDefinition,
}

impl GraphNode {
    fn script(&self, id: NodeId) -> Option<&crate::scripts::ScriptDefinition> {
        match &self.definition {
            NodeDefinition::Script(script) if self.id == id => Some(script),
            NodeDefinition::ModMatrix(matrix) => matrix.script(id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphEndpoint {
    pub node: NodeId,
    pub port: PortKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphEdge {
    pub id: EdgeId,
    pub from: GraphEndpoint,
    pub to: GraphEndpoint,
}

/// One effect inside an ordered channel, return or master [`EffectChain`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub node: GraphNode,
    pub bypassed: bool,
}

/// Ordered effect chain owned by a channel strip, return bus or master bus.
/// Processing order is the `effects` sequence itself; unlike patch graphs,
/// chains carry no cables or explicit output endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectChain {
    pub id: GraphId,
    pub effects: Vec<Effect>,
}

impl EffectChain {
    #[must_use]
    pub const fn empty(id: GraphId) -> Self {
        Self {
            id,
            effects: Vec::new(),
        }
    }
    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<&GraphNode> {
        self.effects
            .iter()
            .find(|effect| effect.node.id == id)
            .map(|effect| &effect.node)
    }
    pub(crate) fn node_mut(&mut self, id: NodeId) -> Option<&mut GraphNode> {
        self.effects
            .iter_mut()
            .find(|effect| effect.node.id == id)
            .map(|effect| &mut effect.node)
    }
    #[must_use]
    pub fn effect(&self, id: NodeId) -> Option<&Effect> {
        self.effects.iter().find(|effect| effect.node.id == id)
    }
    pub(crate) fn effect_mut(&mut self, id: NodeId) -> Option<&mut Effect> {
        self.effects.iter_mut().find(|effect| effect.node.id == id)
    }
    pub fn nodes(&self) -> impl Iterator<Item = &GraphNode> {
        self.effects.iter().map(|effect| &effect.node)
    }
    pub(crate) fn nodes_mut(&mut self) -> impl Iterator<Item = &mut GraphNode> {
        self.effects.iter_mut().map(|effect| &mut effect.node)
    }
    pub fn active_nodes(&self) -> impl Iterator<Item = &GraphNode> {
        self.effects
            .iter()
            .filter(|effect| !effect.bypassed)
            .map(|effect| &effect.node)
    }
    pub fn active_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.active_nodes().map(|node| node.id)
    }
    #[must_use]
    pub fn last_active_id(&self) -> Option<NodeId> {
        self.effects
            .iter()
            .rev()
            .find(|effect| !effect.bypassed)
            .map(|effect| effect.node.id)
    }
    #[must_use]
    pub fn script(&self, id: NodeId) -> Option<&crate::scripts::ScriptDefinition> {
        self.effects
            .iter()
            .find_map(|effect| effect.node.script(id))
    }
    #[must_use]
    pub fn module_of_script(&self, id: NodeId) -> Option<NodeId> {
        self.effects
            .iter()
            .find(|effect| effect.node.script(id).is_some())
            .map(|effect| effect.node.id)
    }
    pub(crate) fn script_mut(
        &mut self,
        id: NodeId,
    ) -> Option<(NodeId, &mut crate::scripts::ScriptDefinition)> {
        self.effects.iter_mut().find_map(|effect| {
            let node = &mut effect.node;
            let script = match &mut node.definition {
                NodeDefinition::Script(script) if node.id == id => script,
                NodeDefinition::ModMatrix(matrix) => matrix.script_mut(id)?,
                _ => return None,
            };
            Some((node.id, script))
        })
    }
    pub(crate) fn validate_script_bindings(&self) -> Result<(), DocumentError> {
        let nodes: Vec<_> = self
            .effects
            .iter()
            .map(|effect| (effect.node.id, &effect.node.definition))
            .collect();
        for effect in &self.effects {
            effect
                .node
                .definition
                .for_each_script(effect.node.id, &mut |owner, script| {
                    script
                        .bindings()
                        .validate_in_nodes(&nodes)
                        .map_err(|cause| DocumentError::ScriptBinding { owner, cause })
                })?;
        }
        Ok(())
    }
    pub(crate) fn walk<O: PersistentId>(&self, owner: O, walk: &mut DocumentWalk) {
        walk.owned(self.id, owner);
        for effect in &self.effects {
            walk.within(effect.node.id, |walk| {
                effect.node.definition.walk(effect.node.id, self.id, walk);
            });
            walk.register_dsp_node(effect.node.id);
        }
    }
}

/// Node/edge pools are unordered. Explicit endpoint references and channel chain
/// order carry intent; reordering declarations never changes identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphDefinition {
    pub id: GraphId,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    #[serde(deserialize_with = "required_option")]
    pub output: Option<GraphEndpoint>,
}

impl GraphDefinition {
    /// The same retained Script binding rules apply wherever this graph is owned.
    pub(crate) fn validate_script_bindings(&self) -> Result<(), DocumentError> {
        for node in &self.nodes {
            node.definition
                .for_each_script(node.id, &mut |owner, script| {
                    script
                        .bindings()
                        .validate_in_graph(self)
                        .map_err(|cause| DocumentError::ScriptBinding { owner, cause })
                })?;
        }
        Ok(())
    }
    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<&GraphNode> {
        self.nodes.iter().find(|node| node.id == id)
    }
    /// A Script of this graph, as a module or in a row of a Mod Matrix.
    #[must_use]
    pub fn script(&self, id: NodeId) -> Option<&crate::scripts::ScriptDefinition> {
        self.nodes.iter().find_map(|node| node.script(id))
    }
    /// The module that is the Script, or that has it in a row.
    #[must_use]
    pub fn module_of_script(&self, id: NodeId) -> Option<NodeId> {
        let mut nodes = self.nodes.iter();
        nodes
            .find(|node| node.script(id).is_some())
            .map(|node| node.id)
    }
    /// A Script, after the module that is it or has it in a row.
    pub(crate) fn script_mut(
        &mut self,
        id: NodeId,
    ) -> Option<(NodeId, &mut crate::scripts::ScriptDefinition)> {
        self.nodes.iter_mut().find_map(|node| {
            let script = match &mut node.definition {
                NodeDefinition::Script(script) if node.id == id => script,
                NodeDefinition::ModMatrix(matrix) => matrix.script_mut(id)?,
                _ => return None,
            };
            Some((node.id, script))
        })
    }
    pub fn canonicalize(&mut self) {
        self.nodes.sort_by_key(|node| node.id);
        self.edges.sort_by_key(|edge| edge.id);
    }

    pub(crate) fn walk<O: PersistentId>(&self, owner: O, walk: &mut DocumentWalk) {
        walk.owned(self.id, owner);
        for node in &self.nodes {
            walk.within(node.id, |walk| {
                node.definition.walk(node.id, self.id, walk);
            });
            walk.register_dsp_node(node.id);
        }
        for edge in &self.edges {
            walk.owned(edge.id, self.id);
            self.endpoint(&edge.from, "edge.from", walk);
            self.endpoint(&edge.to, "edge.to", walk);
        }
        if let Some(output) = &self.output {
            self.endpoint(output, "graph.output", walk);
        }
    }

    pub(crate) fn endpoint(
        &self,
        endpoint: &GraphEndpoint,
        field: &'static str,
        walk: &mut DocumentWalk,
    ) {
        walk.owned_reference(
            endpoint.node,
            EntityOwner::Entity(EntityIdentity::of(self.id)),
            field,
        );
    }
}

impl NodeDefinition {
    /// External detector source carried by detector-capable effects, if any.
    #[must_use]
    pub const fn detector_source(&self) -> Option<DetectorSource> {
        match self {
            Self::Compressor(compressor) => Some(compressor.detector_source),
            Self::NoiseGate(gate) => Some(gate.detector_source),
            Self::Vocoder(vocoder) => Some(vocoder.detector_source),
            _ => None,
        }
    }

    /// Direct `SampleId` references held by non-sampler nodes (e.g. asset-backed
    /// oscillators and convolvers). Checked during document walk so deleting a
    /// referenced sample is refused cleanly.
    pub fn sample_references(&self) -> impl Iterator<Item = SampleId> {
        let id = match self {
            Self::GranularOsc(node) => match node.source {
                GranularSource::Sample { sample, .. } => Some(sample),
                GranularSource::Waveform(_) => None,
            },
            Self::WavetableOscillator(node) => match node.source {
                WavetableSource::Sample { sample, .. } => Some(sample),
                WavetableSource::Bank(_) => None,
            },
            Self::Convolver(node) => match node.source {
                IrSource::Sample { sample, .. } => Some(sample),
                IrSource::Generated(_) => None,
            },
            _ => None,
        };
        id.into_iter()
    }

    /// Optional `(SampleId, SampleRegion)` held by a non-sampler node, for bounds validation
    /// against the referenced sample's frame count.
    pub(crate) const fn sample_region(&self) -> Option<(SampleId, crate::sampling::SampleRegion)> {
        match self {
            Self::GranularOsc(node) => match node.source {
                GranularSource::Sample {
                    sample,
                    region: Some(region),
                    ..
                } => Some((sample, region)),
                _ => None,
            },
            Self::Convolver(node) => match node.source {
                IrSource::Sample {
                    sample,
                    region: Some(region),
                    ..
                } => Some((sample, region)),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn walk_in_mod_grid(&self, node: NodeId, graph: GraphId, walk: &mut DocumentWalk) {
        if let Self::ModMatrix(matrix) = self {
            walk.owned(node, graph);
            matrix.walk_in_mod_grid(node, graph, walk);
        } else {
            self.walk(node, graph, walk);
        }
        walk.register_mod_grid_module(node);
    }

    pub(crate) fn walk(&self, node: NodeId, graph: GraphId, walk: &mut DocumentWalk) {
        walk.owned(node, graph);
        for sample in self.sample_references() {
            walk.reference(sample, "node.sample");
        }
        if let Some(DetectorSource::External(tap)) = self.detector_source() {
            match tap.owner {
                crate::document::AudioTapOwner::Channel(id) => {
                    walk.reference(id, "detector_source.channel");
                }
                crate::document::AudioTapOwner::Bus(id) => {
                    walk.reference(id, "detector_source.bus");
                }
            }
        }
        match self {
            NodeDefinition::Oscillator(_)
            | NodeDefinition::Amplifier(_)
            | NodeDefinition::AudioInput(_)
            | NodeDefinition::AudioUtility(_)
            | NodeDefinition::Chorus(_)
            | NodeDefinition::Compressor(_)
            | NodeDefinition::NoiseGate(_)
            | NodeDefinition::SlewLimiter(_)
            | NodeDefinition::SampleHold(_)
            | NodeDefinition::ClockDivider(_)
            | NodeDefinition::Attenuverter(_)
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
            | NodeDefinition::WavetableOscillator(_) => {}
            NodeDefinition::Script(script) => {
                walk.owned(script.state(), node);
                for target in script.bindings().referenced_nodes() {
                    walk.reference(target, "script.binding.target");
                }
            }
            NodeDefinition::ModMatrix(matrix) => matrix.walk(node, graph, walk),
            NodeDefinition::Sampler(sampler) => walk.reference(sampler.map, "sampler.map"),
        }
    }

    pub(crate) fn for_each_script<E>(
        &self,
        owner: NodeId,
        visit: &mut impl FnMut(NodeId, &crate::scripts::ScriptDefinition) -> Result<(), E>,
    ) -> Result<(), E> {
        match self {
            Self::Script(script) => visit(owner, script),
            Self::ModMatrix(matrix) => matrix.for_each_script(visit),
            Self::Oscillator(_)
            | Self::Amplifier(_)
            | Self::Sampler(_)
            | Self::AudioInput(_)
            | Self::AudioUtility(_)
            | Self::Chorus(_)
            | Self::Compressor(_)
            | Self::NoiseGate(_)
            | Self::SlewLimiter(_)
            | Self::SampleHold(_)
            | Self::ClockDivider(_)
            | Self::Attenuverter(_)
            | Self::Delay(_)
            | Self::Waveshaper(_)
            | Self::Phaser(_)
            | Self::Univibe(_)
            | Self::Flanger(_)
            | Self::EnsembleChorus(_)
            | Self::TransientShaper(_)
            | Self::CrossoverSplitter(_)
            | Self::FrequencyShifter(_)
            | Self::ModalResonator(_)
            | Self::BbdDelay(_)
            | Self::ReverseGateReverb(_)
            | Self::GranularFx(_)
            | Self::ShimmerReverb(_)
            | Self::Vocoder(_)
            | Self::SubOscillator(_)
            | Self::AdditiveOsc(_)
            | Self::AmFormant(_)
            | Self::MechanicalNoise(_)
            | Self::RingMod(_)
            | Self::LadderFilter(_)
            | Self::FormantFilter(_)
            | Self::CombFilter(_)
            | Self::BodyResonance(_)
            | Self::EnvelopeFollower(_)
            | Self::DriftGenerator(_)
            | Self::BeatDetector(_)
            | Self::ChaoticOsc(_)
            | Self::Convolver(_)
            | Self::Euclidean(_)
            | Self::Fof(_)
            | Self::FmSynth(_)
            | Self::Fooglers(_)
            | Self::FractalOsc(_)
            | Self::GranularOsc(_)
            | Self::KeyboardPanner(_)
            | Self::KineticModulator(_)
            | Self::LaSynth(_)
            | Self::MathOscillator(_)
            | Self::PadSynth(_)
            | Self::PhaseVocoder(_)
            | Self::PitchTracker(_)
            | Self::RandomGates(_)
            | Self::SidOscillator(_)
            | Self::SpatialPanner(_)
            | Self::SpectralBlur(_)
            | Self::TuringMachine(_)
            | Self::VectorMixer(_)
            | Self::VocalTract(_)
            | Self::VoiceSynth(_)
            | Self::MidSide(_)
            | Self::TiltEq(_)
            | Self::Distortion(_)
            | Self::Envelope(_)
            | Self::Eq(_)
            | Self::Filter(_)
            | Self::Lfo(_)
            | Self::Limiter(_)
            | Self::Mixer(_)
            | Self::Mseg(_)
            | Self::Noise(_)
            | Self::Reverb(_)
            | Self::StereoOutput(_)
            | Self::LevelMeter(_)
            | Self::Oscilloscope(_)
            | Self::SignalMonitor(_)
            | Self::SpectrumAnalyzer(_)
            | Self::WavetableOscillator(_) => Ok(()),
        }
    }
    pub(crate) fn for_each_script_mut<E>(
        &mut self,
        owner: NodeId,
        visit: &mut impl FnMut(NodeId, &mut crate::scripts::ScriptDefinition) -> Result<(), E>,
    ) -> Result<(), E> {
        match self {
            Self::Script(script) => visit(owner, script),
            Self::ModMatrix(matrix) => matrix.for_each_script_mut(visit),
            Self::Oscillator(_)
            | Self::Amplifier(_)
            | Self::Sampler(_)
            | Self::AudioInput(_)
            | Self::AudioUtility(_)
            | Self::Chorus(_)
            | Self::Compressor(_)
            | Self::NoiseGate(_)
            | Self::SlewLimiter(_)
            | Self::SampleHold(_)
            | Self::ClockDivider(_)
            | Self::Attenuverter(_)
            | Self::Delay(_)
            | Self::Waveshaper(_)
            | Self::Phaser(_)
            | Self::Univibe(_)
            | Self::Flanger(_)
            | Self::EnsembleChorus(_)
            | Self::TransientShaper(_)
            | Self::CrossoverSplitter(_)
            | Self::FrequencyShifter(_)
            | Self::ModalResonator(_)
            | Self::BbdDelay(_)
            | Self::ReverseGateReverb(_)
            | Self::GranularFx(_)
            | Self::ShimmerReverb(_)
            | Self::Vocoder(_)
            | Self::SubOscillator(_)
            | Self::AdditiveOsc(_)
            | Self::AmFormant(_)
            | Self::MechanicalNoise(_)
            | Self::RingMod(_)
            | Self::LadderFilter(_)
            | Self::FormantFilter(_)
            | Self::CombFilter(_)
            | Self::BodyResonance(_)
            | Self::EnvelopeFollower(_)
            | Self::DriftGenerator(_)
            | Self::BeatDetector(_)
            | Self::ChaoticOsc(_)
            | Self::Convolver(_)
            | Self::Euclidean(_)
            | Self::Fof(_)
            | Self::FmSynth(_)
            | Self::Fooglers(_)
            | Self::FractalOsc(_)
            | Self::GranularOsc(_)
            | Self::KeyboardPanner(_)
            | Self::KineticModulator(_)
            | Self::LaSynth(_)
            | Self::MathOscillator(_)
            | Self::PadSynth(_)
            | Self::PhaseVocoder(_)
            | Self::PitchTracker(_)
            | Self::RandomGates(_)
            | Self::SidOscillator(_)
            | Self::SpatialPanner(_)
            | Self::SpectralBlur(_)
            | Self::TuringMachine(_)
            | Self::VectorMixer(_)
            | Self::VocalTract(_)
            | Self::VoiceSynth(_)
            | Self::MidSide(_)
            | Self::TiltEq(_)
            | Self::Distortion(_)
            | Self::Envelope(_)
            | Self::Eq(_)
            | Self::Filter(_)
            | Self::Lfo(_)
            | Self::Limiter(_)
            | Self::Mixer(_)
            | Self::Mseg(_)
            | Self::Noise(_)
            | Self::Reverb(_)
            | Self::StereoOutput(_)
            | Self::LevelMeter(_)
            | Self::Oscilloscope(_)
            | Self::SignalMonitor(_)
            | Self::SpectrumAnalyzer(_)
            | Self::WavetableOscillator(_) => Ok(()),
        }
    }
}
