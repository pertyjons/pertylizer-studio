//! Registry facts derived from each declaration.
use super::*;

/// `P05-S006`: what discovery presents is derived from the declarations and states
/// nothing of its own, and the names it presents can be looked up.
///
/// Each catalog entry is compared field by field against the declaration it came from
/// and against the descriptor admission reads, so a catalog that restated a port or a
/// parameter — the only way discovery and validation could disagree — fails here. Names
/// are unique across kinds and within a kind, because a discovery surface whose names
/// collide cannot be addressed by name.
#[test]
fn discovery_is_derived_from_the_declarations_admission_reads() {
    let catalog = catalog();
    assert_eq!(catalog.len(), DECLARED.len());
    let mut kind_names = std::collections::BTreeSet::new();
    let mut kind_ids = std::collections::BTreeSet::new();
    for (entry, declared) in catalog.iter().zip(DECLARED) {
        assert_eq!(entry.id, declared.id);
        assert!(
            kind_ids.insert(entry.id),
            "{:?} is declared twice",
            entry.id
        );
        assert_eq!(entry.name, declared.name);
        assert!(
            kind_names.insert(entry.name),
            "{} is declared twice",
            entry.name
        );
        let ports: Vec<PortDescription> = entry.ports.clone();
        assert_eq!(ports.len(), declared.ports.len(), "{}", entry.name);
        for (port, spec) in ports.iter().zip(declared.ports) {
            assert_eq!(
                (port.id, port.direction, port.domain, port.layout),
                (spec.id(), spec.direction(), spec.domain(), spec.layout()),
                "{}",
                entry.name
            );
        }
        assert_eq!(
            entry.parameters.len(),
            declared.controls.len(),
            "{}",
            entry.name
        );
        let mut parameter_names = std::collections::BTreeSet::new();
        for (parameter, spec) in entry.parameters.iter().zip(declared.controls) {
            assert_eq!(parameter.id, spec.parameter, "{}", entry.name);
            assert_eq!(parameter.controller, spec.controller);
            assert_eq!(parameter.name, spec.name, "{}", entry.name);
            assert_eq!(parameter.unit, spec.default.unit(), "{}", entry.name);
            assert_eq!(parameter.default, spec.default, "{}", entry.name);
            assert_eq!(parameter.law, spec.law, "{}", entry.name);
            assert_eq!(parameter.rate, spec.rate, "{}", entry.name);
            assert_eq!(parameter.magnitude, spec.magnitude, "{}", entry.name);
            assert!(
                parameter_names.insert(parameter.name),
                "{}: {} twice",
                entry.name,
                parameter.name
            );
            assert!(parameter.default.as_f32().is_finite());
        }
        assert_eq!(entry.playable, declared.note_control.is_some());
        assert_eq!(entry.in_place_safe, declared.in_place_safe);
    }
}

/// `P05-S001`, extended by `P05-S002`: every registry fact about a declared kind is the
/// declaration's.
///
/// Read back through the registry functions rather than from the constant, so this
/// fails if any of them stops forwarding: the descriptor's kernel, ports, controls,
/// in-place eligibility and note control, and both byte attributions, must be the
/// declaration's own values, for every kind `declaration` knows. Mutation-verified by
/// restating any one of them in the function's own arm — the scan in
/// `tests/node_representation.rs` catches the form, and this catches a restated value
/// that happens to differ.
#[test]
fn a_declared_kinds_registry_facts_derive_from_its_declaration() {
    let declared: Vec<IrNodeKind> = every_kind()
        .into_iter()
        .filter(|kind| declaration(*kind).is_some())
        .collect();
    assert_eq!(
        declared.len(),
        DECLARED.len(),
        "every kind but the output node is declared"
    );

    for kind in declared {
        let declared = declaration(kind).expect("filtered on it");
        let descriptor = descriptor(kind).expect("a declared kind has a descriptor");
        assert!(descriptor.kernel.is_same(declared.kernel), "{kind:?}");
        assert_eq!(
            descriptor.ports.iter().collect::<Vec<_>>(),
            declared.ports.to_vec(),
            "{kind:?}"
        );
        assert_eq!(
            descriptor.controls.iter().collect::<Vec<_>>(),
            declared.controls.to_vec(),
            "{kind:?}"
        );
        assert_eq!(descriptor.in_place_safe, declared.in_place_safe, "{kind:?}");
        assert_eq!(descriptor.note_control, declared.note_control, "{kind:?}");
        assert_eq!(
            ports(kind, ChannelLayout::Stereo),
            declared.ports.to_vec(),
            "{kind:?}: the public port set is the declaration's, for any stream"
        );
        assert_eq!(
            prepared_payload_bytes(kind),
            declared.prepared_bytes,
            "{kind:?}"
        );
        assert_eq!(state_payload_bytes(kind), declared.state_bytes, "{kind:?}");
        // The declaration's preparation builds **this** kind's record: a declaration
        // wired to another kind's `prepare_*` is refused rather than rendered.
        let rate = SampleRate::new(48_000.0).expect("a real rate");
        // The sampler prepares against a plan's sample table (ADR-0026), so every kind
        // is prepared against an IR holding one sample and a one-zone map naming it.
        let ir = if matches!(
            kind,
            IrNodeKind::Script { .. } | IrNodeKind::AudioScript { .. }
        ) {
            let mut identity = crate::script::ScriptIdentity::new(
                NodeId::new(0),
                crate::script::ScriptStateId::new(1),
                crate::script::ProjectSeed::new(2),
            );
            let program = match kind {
                IrNodeKind::AudioScript { .. } => {
                    identity.compile_audio("out = 1", rate, ChannelLayout::Mono, &[])
                }
                _ => identity.compile_control("out = 1", rate, &[]),
            }
            .expect("program");
            crate::ir::GraphIr::builder()
                .script(program, crate::ir::ExecutionScope::Global)
                .build()
                .expect("IR")
        } else {
            sampler_fixture()
        };
        let slots = [Some(crate::plan::SampleSlot::new(
            crate::plan::PlanId::FILL,
            0,
        ))];
        let mut sampler_maps = Vec::new();
        let mut context = PrepareContext {
            base_rate: rate,
            rate,
            ir: &ir,
            samples: &slots,
            plan: crate::plan::PlanId::FILL,
            tuning: None,
            sampler_maps: &mut sampler_maps,
        };
        let prepared =
            prepare(NodeId::new(0), kind, &mut context).expect("a declared kind prepares");
        let matches_kind = matches!(
            (kind, &prepared),
            (IrNodeKind::Silence, PreparedNode::Silence)
                | (
                    IrNodeKind::Script { .. } | IrNodeKind::AudioScript { .. },
                    PreparedNode::Script { .. }
                )
                | (IrNodeKind::Constant { .. }, PreparedNode::Constant { .. })
                | (
                    IrNodeKind::ControlConstant { .. },
                    PreparedNode::ControlConstant { .. }
                )
                | (
                    IrNodeKind::ModulationAmount { .. },
                    PreparedNode::ModulationAmount { .. }
                )
                | (
                    IrNodeKind::TransportClock { .. },
                    PreparedNode::TransportClock { .. }
                )
                | (IrNodeKind::Impulse { .. }, PreparedNode::Impulse { .. })
                | (IrNodeKind::Sine { .. }, PreparedNode::Sine { .. })
                | (IrNodeKind::Saw { .. }, PreparedNode::Saw { .. })
                | (IrNodeKind::Gain { .. }, PreparedNode::Gain { .. })
                | (
                    IrNodeKind::VelocityScaler { .. },
                    PreparedNode::VelocityScaler { .. }
                )
                | (IrNodeKind::Channel { .. }, PreparedNode::Channel { .. })
                | (IrNodeKind::Mix, PreparedNode::Mix)
                | (IrNodeKind::MonoSum, PreparedNode::Mix)
                | (IrNodeKind::ControlSum, PreparedNode::Mix)
                | (IrNodeKind::Balance { .. }, PreparedNode::Balance { .. })
                | (IrNodeKind::Trim { .. }, PreparedNode::Trim { .. })
                | (
                    IrNodeKind::MasterGain { .. },
                    PreparedNode::MasterGain { .. }
                )
                | (IrNodeKind::Send { .. }, PreparedNode::Send { .. })
                | (
                    IrNodeKind::PostFaderSend { .. },
                    PreparedNode::PostFaderSend { .. }
                )
                | (IrNodeKind::SoftClip, PreparedNode::SoftClip)
                | (
                    IrNodeKind::Waveshaper { .. },
                    PreparedNode::Waveshaper { .. }
                )
                | (IrNodeKind::Phaser { .. }, PreparedNode::Phaser { .. })
                | (IrNodeKind::Univibe { .. }, PreparedNode::Univibe { .. })
                | (IrNodeKind::Flanger { .. }, PreparedNode::Flanger { .. })
                | (
                    IrNodeKind::EnsembleChorus { .. },
                    PreparedNode::EnsembleChorus { .. }
                )
                | (
                    IrNodeKind::TransientShaper { .. },
                    PreparedNode::TransientShaper { .. }
                )
                | (
                    IrNodeKind::CrossoverSplitter { .. },
                    PreparedNode::CrossoverSplitter { .. }
                )
                | (
                    IrNodeKind::FrequencyShifter { .. },
                    PreparedNode::FrequencyShifter { .. }
                )
                | (
                    IrNodeKind::ModalResonator { .. },
                    PreparedNode::ModalResonator { .. }
                )
                | (IrNodeKind::BbdDelay { .. }, PreparedNode::BbdDelay { .. })
                | (IrNodeKind::Reverb { .. }, PreparedNode::Reverb { .. })
                | (IrNodeKind::Chorus { .. }, PreparedNode::Chorus { .. })
                | (IrNodeKind::Eq { .. }, PreparedNode::Eq { .. })
                | (IrNodeKind::Limiter { .. }, PreparedNode::Limiter { .. })
                | (
                    IrNodeKind::ReverseGateReverb { .. },
                    PreparedNode::ReverseGateReverb { .. }
                )
                | (
                    IrNodeKind::GranularFx { .. },
                    PreparedNode::GranularFx { .. }
                )
                | (
                    IrNodeKind::ShimmerReverb { .. },
                    PreparedNode::ShimmerReverb { .. }
                )
                | (IrNodeKind::Convolver { .. }, PreparedNode::Convolver { .. })
                | (
                    IrNodeKind::PhaseVocoder { .. },
                    PreparedNode::PhaseVocoder { .. }
                )
                | (
                    IrNodeKind::SpectralBlur { .. },
                    PreparedNode::SpectralBlur { .. }
                )
                | (IrNodeKind::Vocoder { .. }, PreparedNode::Vocoder { .. })
                | (
                    IrNodeKind::BodyResonance { .. },
                    PreparedNode::BodyResonance { .. }
                )
                | (
                    IrNodeKind::VectorMixer { .. },
                    PreparedNode::VectorMixer { .. }
                )
                | (
                    IrNodeKind::LadderFilter { .. },
                    PreparedNode::LadderFilter { .. }
                )
                | (
                    IrNodeKind::FormantFilter { .. },
                    PreparedNode::FormantFilter { .. }
                )
                | (
                    IrNodeKind::DriftGenerator { .. },
                    PreparedNode::DriftGenerator { .. }
                )
                | (
                    IrNodeKind::SubOscillator { .. },
                    PreparedNode::SubOscillator { .. }
                )
                | (
                    IrNodeKind::AdditiveOsc { .. },
                    PreparedNode::AdditiveOsc { .. }
                )
                | (IrNodeKind::Noise { .. }, PreparedNode::Noise { .. })
                | (IrNodeKind::Mixer { .. }, PreparedNode::Mixer { .. })
                | (
                    IrNodeKind::ControlMixer { .. },
                    PreparedNode::ControlMixer { .. }
                )
                | (
                    IrNodeKind::AudioInput { .. },
                    PreparedNode::AudioInput { .. }
                )
                | (IrNodeKind::Wavetable { .. }, PreparedNode::Wavetable { .. })
                | (IrNodeKind::Mseg { .. }, PreparedNode::Mseg { .. })
                | (IrNodeKind::AmFormant { .. }, PreparedNode::AmFormant { .. })
                | (IrNodeKind::RingMod { .. }, PreparedNode::RingMod { .. })
                | (
                    IrNodeKind::MechanicalNoise { .. },
                    PreparedNode::MechanicalNoise { .. }
                )
                | (
                    IrNodeKind::KineticModulator { .. },
                    PreparedNode::KineticModulator { .. }
                )
                | (IrNodeKind::Fooglers { .. }, PreparedNode::Fooglers { .. })
                | (IrNodeKind::LaSynth { .. }, PreparedNode::LaSynth { .. })
                | (IrNodeKind::PadSynth { .. }, PreparedNode::PadSynth { .. })
                | (
                    IrNodeKind::ChaoticOsc { .. },
                    PreparedNode::ChaoticOsc { .. }
                )
                | (
                    IrNodeKind::MathOscillator { .. },
                    PreparedNode::MathOscillator { .. }
                )
                | (
                    IrNodeKind::BeatDetector { .. },
                    PreparedNode::BeatDetector { .. }
                )
                | (
                    IrNodeKind::PitchTracker { .. },
                    PreparedNode::PitchTracker { .. }
                )
                | (
                    IrNodeKind::KeyboardPanner { .. },
                    PreparedNode::KeyboardPanner { .. }
                )
                | (
                    IrNodeKind::FractalOsc { .. },
                    PreparedNode::FractalOsc { .. }
                )
                | (IrNodeKind::Euclidean { .. }, PreparedNode::Euclidean { .. })
                | (
                    IrNodeKind::RandomGates { .. },
                    PreparedNode::RandomGates { .. }
                )
                | (
                    IrNodeKind::TuringMachine { .. },
                    PreparedNode::TuringMachine { .. }
                )
                | (
                    IrNodeKind::GranularOsc { .. },
                    PreparedNode::GranularOsc { .. }
                )
                | (
                    IrNodeKind::VocalTract { .. },
                    PreparedNode::VocalTract { .. }
                )
                | (
                    IrNodeKind::SpatialPanner { .. },
                    PreparedNode::SpatialPanner { .. }
                )
                | (IrNodeKind::Fof { .. }, PreparedNode::Fof { .. })
                | (
                    IrNodeKind::VoiceSynth { .. },
                    PreparedNode::VoiceSynth { .. }
                )
                | (
                    IrNodeKind::SidOscillator { .. },
                    PreparedNode::SidOscillator { .. }
                )
                | (IrNodeKind::Oscillator { .. }, PreparedNode::Oscillator(_))
                | (
                    IrNodeKind::MultimodeFilter { .. },
                    PreparedNode::MultimodeFilter(_),
                )
                | (
                    IrNodeKind::EnvelopeFollower { .. },
                    PreparedNode::EnvelopeFollower { .. }
                )
                | (IrNodeKind::MidSide { .. }, PreparedNode::MidSide { .. })
                | (IrNodeKind::TiltEq { .. }, PreparedNode::TiltEq { .. })
                | (IrNodeKind::HardClamp, PreparedNode::HardClamp)
                | (
                    IrNodeKind::Distortion { .. },
                    PreparedNode::Distortion { .. }
                )
                | (IrNodeKind::Delay { .. }, PreparedNode::Delay { .. })
                | (IrNodeKind::Latency { .. }, PreparedNode::Latency { .. })
                | (
                    IrNodeKind::AudioUtility { .. },
                    PreparedNode::AudioUtility { .. }
                )
                | (
                    IrNodeKind::Compressor { .. },
                    PreparedNode::Compressor { .. }
                )
                | (IrNodeKind::NoiseGate { .. }, PreparedNode::NoiseGate { .. })
                | (
                    IrNodeKind::SlewLimiter { .. },
                    PreparedNode::SlewLimiter { .. }
                )
                | (
                    IrNodeKind::SampleHold { .. },
                    PreparedNode::SampleHold { .. }
                )
                | (
                    IrNodeKind::ClockDivider { .. },
                    PreparedNode::ClockDivider { .. }
                )
                | (
                    IrNodeKind::Attenuverter { .. },
                    PreparedNode::Attenuverter { .. }
                )
                | (
                    IrNodeKind::CombFilter { .. },
                    PreparedNode::CombFilter { .. }
                )
                | (IrNodeKind::FmSynth { .. }, PreparedNode::FmSynth { .. })
                | (IrNodeKind::Amplifier, PreparedNode::Amplifier)
                | (
                    IrNodeKind::Monitor | IrNodeKind::StereoMonitor,
                    PreparedNode::Copy
                )
                | (
                    IrNodeKind::StereoToMono { .. },
                    PreparedNode::StereoToMono { .. }
                )
                | (
                    IrNodeKind::VoiceAmplifier { .. },
                    PreparedNode::VoiceAmplifier { .. }
                )
                | (
                    IrNodeKind::VoiceOutput { .. },
                    PreparedNode::VoiceOutput { .. }
                )
                | (
                    IrNodeKind::StereoVelocityScaler { .. },
                    PreparedNode::VelocityScaler { .. }
                )
                | (IrNodeKind::LaneGate { .. }, PreparedNode::LaneGate { .. })
                | (IrNodeKind::Filter { .. }, PreparedNode::Filter { .. })
                | (IrNodeKind::Envelope { .. }, PreparedNode::Envelope { .. })
                | (
                    IrNodeKind::AuxEnvelope { .. },
                    PreparedNode::AuxEnvelope { .. }
                )
                | (IrNodeKind::Sampler { .. }, PreparedNode::Sampler { .. })
                | (
                    IrNodeKind::NoteSampler { .. },
                    PreparedNode::NoteSampler { .. }
                )
                | (IrNodeKind::Lfo { .. }, PreparedNode::Lfo { .. })
                | (
                    IrNodeKind::Controller { .. },
                    PreparedNode::Controller { .. }
                )
                | (IrNodeKind::NoteSource { .. }, PreparedNode::NoteSource)
                | (
                    IrNodeKind::NoteSource { .. },
                    PreparedNode::NoteFrequency { .. }
                )
        );
        assert!(matches_kind, "{kind:?} prepared as {prepared:?}");
        // The kind resolves to the identity its declaration states.
        assert_eq!(kind_id(kind), Some(declared.id), "{kind:?}");
        // And the kind's declaration is one discovery walks — by address, so a second
        // declaration with equal contents would not satisfy it.
        assert!(
            DECLARED
                .iter()
                .any(|listed| std::ptr::eq(*listed, declared)),
            "{kind:?}'s declaration is not in `DECLARED`, so it cannot be discovered"
        );
        // What each kind prepares and keeps, so a zero written where a layout belongs
        // — or a layout where nothing is kept — is caught by kind.
        let (prepares, keeps) = match kind {
            IrNodeKind::Saw { .. }
            | IrNodeKind::Sine { .. }
            | IrNodeKind::Envelope { .. }
            | IrNodeKind::AuxEnvelope { .. } => (true, true),
            IrNodeKind::Controller { .. }
            | IrNodeKind::Constant { .. }
            | IrNodeKind::ControlConstant { .. }
            | IrNodeKind::ModulationAmount { .. }
            | IrNodeKind::TransportClock { .. }
            | IrNodeKind::Impulse { .. }
            | IrNodeKind::Trim { .. }
            | IrNodeKind::MasterGain { .. }
            | IrNodeKind::Gain { .. }
            | IrNodeKind::VectorMixer { .. }
            | IrNodeKind::Waveshaper { .. }
            | IrNodeKind::AudioInput { .. }
            | IrNodeKind::StereoToMono { .. }
            | IrNodeKind::Attenuverter { .. }
            | IrNodeKind::MidSide { .. } => (true, false),
            IrNodeKind::VoiceOutput { .. }
            | IrNodeKind::Mixer { .. }
            | IrNodeKind::ControlMixer { .. }
            | IrNodeKind::Filter { .. }
            | IrNodeKind::VelocityScaler { .. }
            | IrNodeKind::StereoVelocityScaler { .. }
            | IrNodeKind::LaneGate { .. }
            | IrNodeKind::Channel { .. }
            | IrNodeKind::Send { .. }
            | IrNodeKind::PostFaderSend { .. }
            | IrNodeKind::Balance { .. }
            | IrNodeKind::Sampler { .. }
            | IrNodeKind::NoteSampler { .. }
            | IrNodeKind::Script { .. }
            | IrNodeKind::AudioScript { .. }
            | IrNodeKind::Lfo { .. }
            | IrNodeKind::TransientShaper { .. }
            | IrNodeKind::CrossoverSplitter { .. }
            | IrNodeKind::FrequencyShifter { .. }
            | IrNodeKind::ModalResonator { .. }
            | IrNodeKind::BbdDelay { .. }
            | IrNodeKind::Reverb { .. }
            | IrNodeKind::Chorus { .. }
            | IrNodeKind::Eq { .. }
            | IrNodeKind::Limiter { .. }
            | IrNodeKind::ReverseGateReverb { .. }
            | IrNodeKind::GranularFx { .. }
            | IrNodeKind::ShimmerReverb { .. }
            | IrNodeKind::Convolver { .. }
            | IrNodeKind::PhaseVocoder { .. }
            | IrNodeKind::SpectralBlur { .. }
            | IrNodeKind::Vocoder { .. }
            | IrNodeKind::BodyResonance { .. }
            | IrNodeKind::LadderFilter { .. }
            | IrNodeKind::FormantFilter { .. }
            | IrNodeKind::DriftGenerator { .. }
            | IrNodeKind::SubOscillator { .. }
            | IrNodeKind::AdditiveOsc { .. }
            | IrNodeKind::AmFormant { .. }
            | IrNodeKind::RingMod { .. }
            | IrNodeKind::Noise { .. }
            | IrNodeKind::Wavetable { .. }
            | IrNodeKind::Mseg { .. }
            | IrNodeKind::MechanicalNoise { .. }
            | IrNodeKind::KineticModulator { .. }
            | IrNodeKind::Fooglers { .. }
            | IrNodeKind::PadSynth { .. }
            | IrNodeKind::ChaoticOsc { .. }
            | IrNodeKind::MathOscillator { .. }
            | IrNodeKind::BeatDetector { .. }
            | IrNodeKind::PitchTracker { .. }
            | IrNodeKind::KeyboardPanner { .. }
            | IrNodeKind::FractalOsc { .. }
            | IrNodeKind::Euclidean { .. }
            | IrNodeKind::RandomGates { .. }
            | IrNodeKind::TuringMachine { .. }
            | IrNodeKind::GranularOsc { .. }
            | IrNodeKind::VocalTract { .. }
            | IrNodeKind::SpatialPanner { .. }
            | IrNodeKind::Fof { .. }
            | IrNodeKind::VoiceSynth { .. }
            | IrNodeKind::SidOscillator { .. }
            | IrNodeKind::Oscillator { .. }
            | IrNodeKind::MultimodeFilter { .. }
            | IrNodeKind::LaSynth { .. }
            | IrNodeKind::EnvelopeFollower { .. }
            | IrNodeKind::Phaser { .. }
            | IrNodeKind::Univibe { .. }
            | IrNodeKind::Flanger { .. }
            | IrNodeKind::EnsembleChorus { .. }
            | IrNodeKind::TiltEq { .. }
            | IrNodeKind::Distortion { .. }
            | IrNodeKind::Delay { .. }
            | IrNodeKind::AudioUtility { .. }
            | IrNodeKind::Compressor { .. }
            | IrNodeKind::NoiseGate { .. }
            | IrNodeKind::SlewLimiter { .. }
            | IrNodeKind::SampleHold { .. }
            | IrNodeKind::ClockDivider { .. }
            | IrNodeKind::CombFilter { .. }
            | IrNodeKind::FmSynth { .. }
            | IrNodeKind::VoiceAmplifier { .. }
            | IrNodeKind::Latency { .. } => (true, true),
            IrNodeKind::NoteSource {
                kind: crate::controller::NoteSource::Frequency,
            } => (true, true),
            IrNodeKind::NoteSource { .. }
            | IrNodeKind::Silence
            | IrNodeKind::Amplifier
            | IrNodeKind::Mix
            | IrNodeKind::MonoSum
            | IrNodeKind::ControlSum
            | IrNodeKind::SoftClip
            | IrNodeKind::HardClamp
            | IrNodeKind::StereoMonitor
            | IrNodeKind::Monitor => (false, false),
            other => panic!("{other:?} is declared but this test does not know its shape"),
        };
        assert_eq!(
            (declared.prepared_bytes > 0, declared.state_bytes > 0),
            (prepares, keeps),
            "{kind:?}"
        );
        // ADR-0005's first condition, per kind: the three kinds that take an
        // input each compute an output sample from that sample and their own state, so
        // writing over the input changes nothing; a source has no input to overwrite.
        // Flipping the flag is behaviour-preserving — the arena simply allocates — so
        // nothing else notices, and this is what holds the declaration to the fact.
        assert_eq!(
            declared.in_place_safe,
            matches!(
                kind,
                IrNodeKind::Amplifier
                    | IrNodeKind::VoiceAmplifier { .. }
                    | IrNodeKind::VoiceOutput { .. }
                    | IrNodeKind::StereoVelocityScaler { .. }
                    | IrNodeKind::LaneGate { .. }
                    | IrNodeKind::StereoMonitor
                    | IrNodeKind::Monitor
                    | IrNodeKind::Gain { .. }
                    | IrNodeKind::VelocityScaler { .. }
                    | IrNodeKind::Channel { .. }
                    | IrNodeKind::Mix
                    | IrNodeKind::MonoSum
                    | IrNodeKind::ControlSum
                    | IrNodeKind::Balance { .. }
                    | IrNodeKind::Trim { .. }
                    | IrNodeKind::MasterGain { .. }
                    | IrNodeKind::Send { .. }
                    | IrNodeKind::PostFaderSend { .. }
                    | IrNodeKind::SoftClip
                    | IrNodeKind::HardClamp
                    | IrNodeKind::Waveshaper { .. }
                    | IrNodeKind::Phaser { .. }
                    | IrNodeKind::Univibe { .. }
                    | IrNodeKind::Flanger { .. }
                    | IrNodeKind::EnsembleChorus { .. }
                    | IrNodeKind::TransientShaper { .. }
                    | IrNodeKind::CrossoverSplitter { .. }
                    | IrNodeKind::FrequencyShifter { .. }
                    | IrNodeKind::ModalResonator { .. }
                    | IrNodeKind::BbdDelay { .. }
                    | IrNodeKind::Reverb { .. }
                    | IrNodeKind::Chorus { .. }
                    | IrNodeKind::Eq { .. }
                    | IrNodeKind::Limiter { .. }
                    | IrNodeKind::ReverseGateReverb { .. }
                    | IrNodeKind::GranularFx { .. }
                    | IrNodeKind::ShimmerReverb { .. }
                    | IrNodeKind::Convolver { .. }
                    | IrNodeKind::PhaseVocoder { .. }
                    | IrNodeKind::SpectralBlur { .. }
                    | IrNodeKind::Vocoder { .. }
                    | IrNodeKind::MidSide { .. }
                    | IrNodeKind::Attenuverter { .. }
                    | IrNodeKind::TiltEq { .. }
                    | IrNodeKind::Distortion { .. }
                    | IrNodeKind::Delay { .. }
                    | IrNodeKind::AudioUtility { .. }
                    | IrNodeKind::Compressor { .. }
                    | IrNodeKind::NoiseGate { .. }
                    | IrNodeKind::Latency { .. }
                    | IrNodeKind::Filter { .. }
            ),
            "{kind:?}"
        );
    }

    // And each declaration says what its kind is. The sawtooth is a pitched source: its
    // frequency is a sample-positioned pitch destination and no note plays it directly.
    assert!(
        SAW.controls
            .iter()
            .any(|c| c.magnitude == Some(NoteMagnitude::Pitch) && c.rate == ControlRate::Sample)
            && SAW.note_control.is_none()
    );
    // The envelope is the played node: its gate is the note control, sample-positioned,
    // and its velocity is the velocity destination, also sample-positioned.
    let gate = ENVELOPE
        .controls
        .iter()
        .find(|c| Some(c.control) == ENVELOPE.note_control)
        .expect("the note control is one of the declared controls");
    assert_eq!(gate.rate, ControlRate::Sample);
    assert!(
        ENVELOPE
            .controls
            .iter()
            .any(|c| c.magnitude == Some(NoteMagnitude::Velocity) && c.rate == ControlRate::Sample)
    );
}
