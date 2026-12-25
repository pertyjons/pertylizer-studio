//! Exhaustive rewriting of current DSP graph content and associated authored order.

use super::{CopyContext, CopyReferenceBindings, CopyReferenceError};
use crate::{
    graph::{
        AmplifierDefinition, DspGraphRole, GraphDefinition, GraphEdge, GraphEndpoint, GraphNode,
        NodeDefinition, OscillatorDefinition, SamplerDefinition,
    },
    identity::{GraphId, NodeId, PersistentId},
};

/// Prepared DTO content, requiring whole-candidate validation before publication.
/// Ordered containers carry their order alongside the graph; patch graphs do not.
#[derive(Debug)]
#[must_use]
pub struct CopiedDspGraph {
    graph: GraphDefinition,
    role: DspGraphRole,
    order: Option<Vec<NodeId>>,
}
impl CopiedDspGraph {
    pub fn graph(&self) -> &GraphDefinition {
        &self.graph
    }
    pub const fn role(&self) -> DspGraphRole {
        self.role
    }
    pub fn order(&self) -> Option<&[NodeId]> {
        self.order.as_deref()
    }
    /// Attach graph and order together using an explicit containing-model rule.
    #[must_use]
    pub fn into_parts(self) -> (GraphDefinition, Option<Vec<NodeId>>) {
        (self.graph, self.order)
    }
}

impl CopyContext {
    /// Read only the selected graph in the captured source, never caller DTOs.
    /// This prepares content, not a destination attachment or publication.
    pub fn copy_dsp_graph(
        &self,
        graph: GraphId,
        bindings: &CopyReferenceBindings<'_>,
    ) -> Result<CopiedDspGraph, CopyReferenceError> {
        bindings.check_plan(self)?;
        self.census.require(graph)?;
        let capture = self
            .source
            .dsp_graph(graph)
            .ok_or(CopyReferenceError::NotDspGraph(graph))?;
        let graph = rewrite_graph(self, capture.graph, bindings)?;
        let order = capture
            .order
            .map(|order| {
                order
                    .iter()
                    .map(|node| owned(self, *node))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        Ok(CopiedDspGraph {
            graph,
            order,
            role: capture.role,
        })
    }
}

pub(super) fn owned<I: PersistentId>(plan: &CopyContext, id: I) -> Result<I, CopyReferenceError> {
    Ok(plan.remap_owned(&plan.qualify_owned(id)?)?)
}
pub(super) fn endpoint(
    plan: &CopyContext,
    source: &GraphEndpoint,
) -> Result<GraphEndpoint, CopyReferenceError> {
    let GraphEndpoint { node, port } = source;
    Ok(GraphEndpoint {
        node: owned(plan, *node)?,
        port: port.clone(),
    })
}
fn rewrite_graph(
    plan: &CopyContext,
    source: &GraphDefinition,
    bindings: &CopyReferenceBindings<'_>,
) -> Result<GraphDefinition, CopyReferenceError> {
    let GraphDefinition {
        id,
        nodes,
        edges,
        output,
    } = source;
    Ok(GraphDefinition {
        id: owned(plan, *id)?,
        nodes: rewrite_nodes(plan, nodes, bindings)?,
        edges: rewrite_edges(plan, edges)?,
        output: output
            .as_ref()
            .map(|output| endpoint(plan, output))
            .transpose()?,
    })
}
pub(super) fn rewrite_nodes(
    plan: &CopyContext,
    nodes: &[GraphNode],
    bindings: &CopyReferenceBindings<'_>,
) -> Result<Vec<GraphNode>, CopyReferenceError> {
    nodes
        .iter()
        .map(|source| {
            let GraphNode {
                id,
                description,
                definition,
            } = source;
            Ok(GraphNode {
                id: owned(plan, *id)?,
                description: description.clone(),
                definition: node_definition(plan, definition, bindings)?,
            })
        })
        .collect::<Result<Vec<_>, CopyReferenceError>>()
}
pub(super) fn rewrite_edges(
    plan: &CopyContext,
    edges: &[GraphEdge],
) -> Result<Vec<GraphEdge>, CopyReferenceError> {
    edges
        .iter()
        .map(|source| {
            let GraphEdge { id, from, to } = source;
            Ok(GraphEdge {
                id: owned(plan, *id)?,
                from: endpoint(plan, from)?,
                to: endpoint(plan, to)?,
            })
        })
        .collect::<Result<Vec<_>, CopyReferenceError>>()
}
pub(super) fn node_definition(
    plan: &CopyContext,
    source: &NodeDefinition,
    bindings: &CopyReferenceBindings<'_>,
) -> Result<NodeDefinition, CopyReferenceError> {
    Ok(match source {
        NodeDefinition::LevelMeter(definition) => {
            NodeDefinition::LevelMeter(definition.copy_authoring())
        }
        NodeDefinition::Oscilloscope(definition) => {
            NodeDefinition::Oscilloscope(definition.copy_authoring())
        }
        NodeDefinition::SignalMonitor(definition) => {
            NodeDefinition::SignalMonitor(definition.copy_authoring())
        }
        NodeDefinition::SpectrumAnalyzer(definition) => {
            NodeDefinition::SpectrumAnalyzer(definition.copy_authoring())
        }

        NodeDefinition::AudioInput(definition) => {
            NodeDefinition::AudioInput(definition.copy_authoring())
        }
        NodeDefinition::Chorus(definition) => NodeDefinition::Chorus(definition.copy_authoring()),
        NodeDefinition::Compressor(definition) => {
            NodeDefinition::Compressor(definition.copy_authoring())
        }
        NodeDefinition::Delay(definition) => NodeDefinition::Delay(definition.copy_authoring()),
        NodeDefinition::Waveshaper(definition) => {
            NodeDefinition::Waveshaper(definition.copy_authoring())
        }
        NodeDefinition::Phaser(definition) => NodeDefinition::Phaser(definition.copy_authoring()),
        NodeDefinition::Univibe(definition) => NodeDefinition::Univibe(definition.copy_authoring()),
        NodeDefinition::Flanger(definition) => NodeDefinition::Flanger(definition.copy_authoring()),
        NodeDefinition::EnsembleChorus(definition) => {
            NodeDefinition::EnsembleChorus(definition.copy_authoring())
        }
        NodeDefinition::TransientShaper(definition) => {
            NodeDefinition::TransientShaper(definition.copy_authoring())
        }
        NodeDefinition::CrossoverSplitter(definition) => {
            NodeDefinition::CrossoverSplitter(definition.copy_authoring())
        }
        NodeDefinition::FrequencyShifter(definition) => {
            NodeDefinition::FrequencyShifter(definition.copy_authoring())
        }
        NodeDefinition::ModalResonator(definition) => {
            NodeDefinition::ModalResonator(definition.copy_authoring())
        }
        NodeDefinition::BbdDelay(definition) => {
            NodeDefinition::BbdDelay(definition.copy_authoring())
        }
        NodeDefinition::ReverseGateReverb(definition) => {
            NodeDefinition::ReverseGateReverb(definition.copy_authoring())
        }
        NodeDefinition::GranularFx(definition) => {
            NodeDefinition::GranularFx(definition.copy_authoring())
        }
        NodeDefinition::ShimmerReverb(definition) => {
            NodeDefinition::ShimmerReverb(definition.copy_authoring())
        }
        NodeDefinition::Vocoder(definition) => NodeDefinition::Vocoder(definition.copy_authoring()),
        NodeDefinition::SubOscillator(definition) => {
            NodeDefinition::SubOscillator(definition.copy_authoring())
        }
        NodeDefinition::AdditiveOsc(definition) => {
            NodeDefinition::AdditiveOsc(definition.copy_authoring())
        }
        NodeDefinition::AmFormant(definition) => {
            NodeDefinition::AmFormant(definition.copy_authoring())
        }
        NodeDefinition::MechanicalNoise(definition) => {
            NodeDefinition::MechanicalNoise(definition.copy_authoring())
        }
        NodeDefinition::RingMod(definition) => NodeDefinition::RingMod(definition.copy_authoring()),
        NodeDefinition::LadderFilter(definition) => {
            NodeDefinition::LadderFilter(definition.copy_authoring())
        }
        NodeDefinition::FormantFilter(definition) => {
            NodeDefinition::FormantFilter(definition.copy_authoring())
        }
        NodeDefinition::BodyResonance(definition) => {
            NodeDefinition::BodyResonance(definition.copy_authoring())
        }
        NodeDefinition::EnvelopeFollower(definition) => {
            NodeDefinition::EnvelopeFollower(definition.copy_authoring())
        }
        NodeDefinition::DriftGenerator(definition) => {
            NodeDefinition::DriftGenerator(definition.copy_authoring())
        }
        NodeDefinition::BeatDetector(definition) => {
            NodeDefinition::BeatDetector(definition.copy_authoring())
        }
        NodeDefinition::ChaoticOsc(definition) => {
            NodeDefinition::ChaoticOsc(definition.copy_authoring())
        }
        NodeDefinition::Convolver(definition) => {
            NodeDefinition::Convolver(definition.copy_authoring())
        }
        NodeDefinition::Euclidean(definition) => {
            NodeDefinition::Euclidean(definition.copy_authoring())
        }
        NodeDefinition::Fof(definition) => NodeDefinition::Fof(definition.copy_authoring()),
        NodeDefinition::Fooglers(definition) => {
            NodeDefinition::Fooglers(definition.copy_authoring())
        }
        NodeDefinition::FractalOsc(definition) => {
            NodeDefinition::FractalOsc(definition.copy_authoring())
        }
        NodeDefinition::GranularOsc(definition) => {
            NodeDefinition::GranularOsc(definition.copy_authoring())
        }
        NodeDefinition::KeyboardPanner(definition) => {
            NodeDefinition::KeyboardPanner(definition.copy_authoring())
        }
        NodeDefinition::KineticModulator(definition) => {
            NodeDefinition::KineticModulator(definition.copy_authoring())
        }
        NodeDefinition::LaSynth(definition) => NodeDefinition::LaSynth(definition.copy_authoring()),
        NodeDefinition::MathOscillator(definition) => {
            NodeDefinition::MathOscillator(definition.copy_authoring())
        }
        NodeDefinition::PadSynth(definition) => {
            NodeDefinition::PadSynth(definition.copy_authoring())
        }
        NodeDefinition::PhaseVocoder(definition) => {
            NodeDefinition::PhaseVocoder(definition.copy_authoring())
        }
        NodeDefinition::PitchTracker(definition) => {
            NodeDefinition::PitchTracker(definition.copy_authoring())
        }
        NodeDefinition::RandomGates(definition) => {
            NodeDefinition::RandomGates(definition.copy_authoring())
        }
        NodeDefinition::SidOscillator(definition) => {
            NodeDefinition::SidOscillator(definition.copy_authoring())
        }
        NodeDefinition::SpatialPanner(definition) => {
            NodeDefinition::SpatialPanner(definition.copy_authoring())
        }
        NodeDefinition::SpectralBlur(definition) => {
            NodeDefinition::SpectralBlur(definition.copy_authoring())
        }
        NodeDefinition::TuringMachine(definition) => {
            NodeDefinition::TuringMachine(definition.copy_authoring())
        }
        NodeDefinition::VectorMixer(definition) => {
            NodeDefinition::VectorMixer(definition.copy_authoring())
        }
        NodeDefinition::VocalTract(definition) => {
            NodeDefinition::VocalTract(definition.copy_authoring())
        }
        NodeDefinition::VoiceSynth(definition) => {
            NodeDefinition::VoiceSynth(definition.copy_authoring())
        }
        NodeDefinition::MidSide(definition) => NodeDefinition::MidSide(definition.copy_authoring()),
        NodeDefinition::TiltEq(definition) => NodeDefinition::TiltEq(definition.copy_authoring()),
        NodeDefinition::Distortion(definition) => {
            NodeDefinition::Distortion(definition.copy_authoring())
        }
        NodeDefinition::Envelope(definition) => {
            NodeDefinition::Envelope(definition.copy_authoring())
        }
        NodeDefinition::Eq(definition) => NodeDefinition::Eq(definition.copy_authoring()),
        NodeDefinition::Filter(definition) => NodeDefinition::Filter(definition.copy_authoring()),
        NodeDefinition::Lfo(definition) => NodeDefinition::Lfo(definition.copy_authoring()),
        NodeDefinition::Limiter(definition) => NodeDefinition::Limiter(definition.copy_authoring()),
        NodeDefinition::Mixer(definition) => NodeDefinition::Mixer(definition.copy_authoring()),
        NodeDefinition::Mseg(definition) => NodeDefinition::Mseg(definition.copy_authoring()),
        NodeDefinition::Noise(definition) => NodeDefinition::Noise(definition.copy_authoring()),
        NodeDefinition::Reverb(definition) => NodeDefinition::Reverb(definition.copy_authoring()),
        NodeDefinition::StereoOutput(definition) => {
            NodeDefinition::StereoOutput(definition.copy_authoring())
        }
        NodeDefinition::WavetableOscillator(definition) => {
            NodeDefinition::WavetableOscillator(definition.copy_authoring())
        }
        NodeDefinition::ModMatrix(matrix) => NodeDefinition::ModMatrix(Box::new(matrix.rewrite(
            |node| bindings.required(node),
            |node| owned(plan, node),
            |state| owned(plan, state),
        )?)),
        NodeDefinition::Script(script) => NodeDefinition::Script(
            script.with_copied_state(owned(plan, script.state())?, |target| owned(plan, target))?,
        ),
        NodeDefinition::Oscillator(oscillator) => {
            let OscillatorDefinition {
                waveform: _,
                frequency: _,
                detune: _,
                octave: _,
                pulse_width: _,
                level: _,
                phase: _,
                fm_mode: _,
                fm_amount: _,
                unison_voices: _,
                unison_detune: _,
                unison_spread: _,
                unison_phase_random: _,
                cross_mod_amount: _,
                anti_alias: _,
                glide_time: _,
            } = oscillator;
            NodeDefinition::Oscillator(oscillator.clone())
        }
        NodeDefinition::Amplifier(amplifier) => {
            let AmplifierDefinition {
                level: _,
                pan: _,
                cv_bipolar: _,
            } = amplifier;
            NodeDefinition::Amplifier(amplifier.clone())
        }
        NodeDefinition::Sampler(sampler) => {
            let SamplerDefinition {
                map,
                pitch_tracking: _,
                level: _,
                play_mode: _,
                direction: _,
                velocity_sensitivity: _,
                fine_tune: _,
                start_offset: _,
            } = sampler;
            let mut copied = sampler.clone();
            copied.map = bindings.required(*map)?;
            NodeDefinition::Sampler(copied)
        }
    })
}

impl super::CopyIdentityPlan {
    /// Read only the selected graph in the captured source, never caller DTOs.
    /// This prepares content, not a destination attachment or publication.
    pub fn copy_dsp_graph(
        &self,
        graph: GraphId,
        bindings: &CopyReferenceBindings<'_>,
    ) -> Result<CopiedDspGraph, CopyReferenceError> {
        self.context.copy_dsp_graph(graph, bindings)
    }
}
