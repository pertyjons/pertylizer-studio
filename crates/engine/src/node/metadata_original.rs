//! Frozen 10f5d043 descriptor producers; imports/callers/owned record name only.
use super::*;
#[derive(Debug, Clone)]
pub(crate) struct OriginalDescriptor<'a> {
    /// The kernel that renders it.
    pub(crate) kernel: Kernel,
    /// The ports it declares, given the stream the plan renders into.
    pub(crate) ports: Vec<PortSpec>,
    /// The controls a parameter event can move.
    pub(crate) controls: Vec<ControlSpec<'a>>,
    /// Whether writing its output over its first input changes its result.
    ///
    /// ADR-0005 clause 5's *first* condition. The arena's second condition — that the
    /// input is not read again — is not a property of the node and stays there.
    pub(crate) in_place_safe: bool,
    /// The control a note edge moves, where the kind can be played at all.
    ///
    /// `None` for every kind that is not playable, which is what makes
    /// [`crate::plan::CompiledPlan::resolve_note`] able to refuse a node a caller cannot
    /// send a note to instead of accepting an event that would do nothing.
    pub(crate) note_control: Option<ControlIndex>,
}
impl NodeDeclaration {
    pub(super) fn descriptor_original(&self) -> OriginalDescriptor<'static> {
        OriginalDescriptor {
            kernel: self.kernel,
            ports: self.ports.to_vec(),
            controls: self.controls.to_vec(),
            in_place_safe: self.in_place_safe,
            note_control: self.note_control,
        }
    }
}
pub(crate) fn descriptor_original(kind: IrNodeKind) -> Option<OriginalDescriptor<'static>> {
    let declared = declaration(kind);
    // Every kind but the output node is declared, so every arm below defers to its
    // declaration and states nothing; `tests/node_representation.rs` holds each to that
    // form. The match stays exhaustive rather than collapsing to `declared.map(..)` so that
    // a kind added to the IR is a compile error here until `declaration` knows it.
    match kind {
        IrNodeKind::Output => None,
        IrNodeKind::Silence => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Constant { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::ControlConstant { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::TransportClock { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Impulse { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Sine { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Saw { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Envelope { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::AuxEnvelope { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Amplifier => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::VoiceAmplifier { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Monitor => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::StereoMonitor => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::StereoToMono => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Filter { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Gain { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::VelocityScaler { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::StereoVelocityScaler { .. } => {
            declared.map(NodeDeclaration::descriptor_original)
        }
        IrNodeKind::Channel { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Mix => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::MonoSum => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::ControlSum => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Balance { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Trim { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::MasterGain { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Send { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::PostFaderSend { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::SoftClip => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Waveshaper { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Phaser { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Univibe { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Flanger { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::EnsembleChorus { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::TransientShaper { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::CrossoverSplitter { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::FrequencyShifter { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::ModalResonator { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::BbdDelay { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Reverb { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Chorus { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Eq { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Limiter { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::ReverseGateReverb { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::GranularFx { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::ShimmerReverb { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Convolver { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::PhaseVocoder { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::SpectralBlur { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Vocoder { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::BodyResonance { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::VectorMixer { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::LadderFilter { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::FormantFilter { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::DriftGenerator { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::SubOscillator { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::AdditiveOsc { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::AmFormant { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::RingMod { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Noise { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Mixer { .. } | IrNodeKind::ControlMixer { .. } => {
            declared.map(NodeDeclaration::descriptor_original)
        }
        IrNodeKind::Wavetable { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Mseg { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::AudioInput { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::MechanicalNoise { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::KineticModulator { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Fooglers { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::PadSynth { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::ChaoticOsc { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::MathOscillator { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::BeatDetector { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::PitchTracker { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::KeyboardPanner { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::FractalOsc { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Euclidean { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::RandomGates { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::TuringMachine { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::GranularOsc { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::VocalTract { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::SpatialPanner { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Fof { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::VoiceSynth { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::SidOscillator { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Oscillator { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::MultimodeFilter { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::LaSynth { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::EnvelopeFollower { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::MidSide { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::TiltEq { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::HardClamp => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Distortion { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::HardClipDistortion { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::TubeDistortion { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::FoldbackDistortion { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::BitcrushDistortion { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::VariableDistortion { .. } => declared.map(NodeDeclaration::descriptor_original),

        IrNodeKind::Delay { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Latency { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Compressor { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::VoiceOutput { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::FeedbackDelay => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. } => {
            declared.map(NodeDeclaration::descriptor_original)
        }
        IrNodeKind::Controller { .. } | IrNodeKind::NoteSource { .. } => {
            declared.map(NodeDeclaration::descriptor_original)
        }
        IrNodeKind::Lfo { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::Script { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::AudioScript { .. } => declared.map(NodeDeclaration::descriptor_original),
        IrNodeKind::NoteScript { .. } => declared.map(NodeDeclaration::descriptor_original),
    }
}
pub fn ports_original(kind: IrNodeKind, stream: ChannelLayout) -> Vec<PortSpec> {
    match descriptor_original(kind) {
        Some(descriptor) => descriptor.ports,
        None => vec![PortSpec::new(
            crate::ir::PortId::FIRST,
            PortDirection::Input,
            SignalDomain::Audio,
            stream,
        )],
    }
}
pub(crate) fn copy_descriptor_original() -> OriginalDescriptor<'static> {
    OriginalDescriptor {
        kernel: kernels::COPY,
        ports: vec![audio_in(crate::ir::PortId::FIRST), audio_out()],
        controls: Vec::new(),
        // A copy exists to produce a second buffer. Writing it over its own input would
        // leave one buffer where the plan needs two.
        in_place_safe: false,
        note_control: None,
    }
}
pub(crate) fn accumulate_descriptor_original() -> OriginalDescriptor<'static> {
    OriginalDescriptor {
        kernel: kernels::ACCUMULATE,
        ports: vec![
            audio_in(crate::ir::PortId::FIRST),
            audio_in(crate::ir::PortId::new(1)),
            audio_out(),
        ],
        controls: Vec::new(),
        in_place_safe: false,
        note_control: None,
    }
}
pub(crate) fn latency_descriptor_original() -> OriginalDescriptor<'static> {
    LATENCY.descriptor_original()
}
