//! Typed drafts and positions for authored factories.
use super::*;
use perty_core::{
    midi::MidiNote,
    sampler::{PlayDirection, SamplerPlayMode},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryEndpoint {
    pub node: FactoryNodePosition,
    pub port: PortKey,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryConnection {
    pub from: FactoryEndpoint,
    pub to: FactoryEndpoint,
}
#[derive(Debug, Clone, PartialEq)]
pub struct NodeDraft {
    pub description: String,
    pub factory: NativeNodeFactory,
}
#[derive(Debug, Clone, PartialEq)]
pub struct GraphDraft {
    pub nodes: Vec<NodeDraft>,
    pub connections: Vec<FactoryConnection>,
    pub output: Option<FactoryEndpoint>,
}

/// Every sampler voice field, separate from the qualified map reference.
#[derive(Debug, Clone, PartialEq)]
pub struct SamplerParameters {
    pub pitch_tracking: bool,
    pub level: LinearGain,
    pub play_mode: SamplerPlayMode,
    pub direction: PlayDirection,
    pub velocity_sensitivity: crate::sampling::UnitValue,
    pub fine_tune: crate::values::AuthoredCents,
    pub start_offset: crate::sampling::UnitValue,
}
macro_rules! native_factories {
    ($($variant:ident($definition:ty)),* $(,)?) => {
        /// Factory payloads never contain caller-supplied creation identities.
        /// A Mod Matrix is created empty: its routes are set by field edits,
        /// which the document's reference rules check. Factories for hosted
        /// modules or references remain a separate scope.
        #[derive(Debug, Clone, PartialEq)]
        pub enum NativeNodeFactory {
            $($variant($definition),)*
            Mseg(Box<crate::native::MsegDefinition>),
            ModMatrix,
            Sampler {map:SampleMapTarget,parameters:SamplerParameters},
            Script { domain: ScriptDomain, source: ScriptSourceText, reserve_names: Vec<ParameterKey> },
        }
        impl NativeNodeFactory {
            pub(in super::super) fn create(self, base: &ProjectDocument, batch: &mut AllocationBatch, created: &mut Vec<EntityIdentity>, samples:&samples::SampleState) -> Result<NodeDefinition,EditError> {
                let definition = match self {
                    $(Self::$variant(config) => NodeDefinition::$variant(config),)*
                    Self::Mseg(config)=>NodeDefinition::Mseg(*config),
                    Self::ModMatrix=>NodeDefinition::ModMatrix(Box::default()),
                    Self::Sampler {map,parameters} => {
                        let map=samples.resolve_map(base,map)?;
                        let SamplerParameters {pitch_tracking,level,play_mode,direction,velocity_sensitivity,fine_tune,start_offset}=parameters;
                        NodeDefinition::Sampler(crate::graph::SamplerDefinition {map,pitch_tracking,level,play_mode,direction,velocity_sensitivity,fine_tune,start_offset})
                    }
                    Self::Script {domain,source,reserve_names} => {
                        let state = batch.allocate()?;
                        let definition = scripts::new_script(domain,state,source,reserve_names)?;
                        created.push(EntityIdentity::of(state));
                        NodeDefinition::Script(definition)
                    }
                };
                super::super::edits::require_detector_source(base.data(), definition.detector_source())?;
                Ok(definition)
            }
        }
    };
}
native_factories! {
    Oscillator(crate::graph::OscillatorDefinition), Amplifier(crate::graph::AmplifierDefinition),
    LevelMeter(crate::native::LevelMeterDefinition), Oscilloscope(crate::native::OscilloscopeDefinition),
    SignalMonitor(crate::native::SignalMonitorDefinition), SpectrumAnalyzer(crate::native::SpectrumAnalyzerDefinition),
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
    Distortion(crate::native::DistortionDefinition), Envelope(crate::native::EnvelopeDefinition),
    Eq(crate::native::EqDefinition), Filter(crate::native::FilterDefinition), Lfo(crate::native::LfoDefinition),
    Limiter(crate::native::LimiterDefinition), Mixer(crate::native::MixerDefinition),
    Noise(crate::native::NoiseDefinition), Reverb(crate::native::ReverbDefinition), StereoOutput(crate::native::StereoOutputDefinition),
    WavetableOscillator(crate::native::WavetableOscillatorDefinition),
}
#[derive(Debug, Clone, PartialEq)]
pub struct PatchDraft {
    pub metadata: PatchMetadata,
    pub output_trim: LinearGain,
    pub graph: GraphDraft,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelDraft {
    pub mix: ChannelMix,
    pub effects: Vec<NodeDraft>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct BoundTrackDraft {
    pub metadata: TrackMetadata,
    pub mix: TrackPerformanceMix,
    pub sends: Vec<TrackSendBinding>,
}
/// Creates a fresh owned instrument tree on every admission, optionally with a
/// fresh bound track. Graph endpoints and effect order use local factory positions.
#[derive(Debug, Clone, PartialEq)]
pub struct InstrumentDraft {
    pub name: String,
    pub description: String,
    pub category: InstrumentCategory,
    pub color: Option<ProjectColor>,
    pub performance: PerformanceSettings,
    pub trim: LinearGain,
    pub patch: PatchDraft,
    pub channel: ChannelDraft,
    pub track: Option<BoundTrackDraft>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct NoteDraft {
    pub start: ClipTick,
    pub duration: Option<TickSpan>,
    pub pitch: MidiNote,
    pub velocity: NoteVelocity,
    pub legato: bool,
    pub glide: Option<NoteGlide>,
    pub expression: Option<NoteExpression>,
    pub ornament: Option<Ornament>,
    pub note_graph: Option<GraphId>,
}
/// The complete content of a note, without its identity.
impl From<&crate::notes::Note> for NoteDraft {
    fn from(note: &crate::notes::Note) -> Self {
        Self {
            start: note.start,
            duration: note.duration,
            pitch: note.pitch,
            velocity: note.velocity,
            legato: note.legato,
            glide: note.glide.clone(),
            expression: note.expression.clone(),
            ornament: note.ornament.clone(),
            note_graph: note.note_graph,
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct PatternDraft {
    pub name: String,
    pub description: String,
    pub length: ClipLength,
    pub note_graph: Option<GraphId>,
    pub notes: Vec<NoteDraft>,
}
/// Existing IDs require the captured base; local positions require an earlier
/// successful pattern factory in the same atomic edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternTarget {
    Existing(PatternId),
    CreatedBy(OperationPosition),
}
