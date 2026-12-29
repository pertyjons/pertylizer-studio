//! P02-T005: prepared data is separated from mutable state, and the loop dispatches.
//!
//! [ADR-0004](../../../docs/decisions/ADR-0004-native-node-representation.md) clause
//! 5 is the claim under test: a kernel takes prepared data, mutable state, and slots, and
//! **never `&self`**. Two consequences follow, and neither is visible in a render that
//! uses one plan once — which is why they are checked here rather than assumed:
//!
//! - rendering a node cannot change its configuration, so a plan is still the plan it was
//!   after a stream has run;
//! - one prepared node can serve several states, which is what Phase 6's voice pool needs
//!   and what a shared `&mut self` node would quietly prevent.
//!
//! The dispatch half — that the render loop contains no per-kind control flow — is a
//! source property, and `tests/render_loop_purity.rs` owns it.

mod common;

use common::{OUTPUT, SOURCE, admit, profile};
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain, parameters,
};
use perty_engine::offline::{OfflineEvent, render_offline};
use perty_engine::plan::{CompiledPlan, PlanOp};
use perty_engine::quantities::{Amplitude, ChannelLayout, Gain, Hertz, ParameterValue};
use perty_engine::render::{
    AudioBlockMut, EventEnvelope, EventPayload, Renderer, TimedEvent, TimedEvents,
};
use perty_engine::stream::StreamControl;
use perty_engine::time::{FrameCount, PlanPosition, SampleTime, StreamAnchor, TimeSource};

fn sine(frequency: f32) -> IrNodeKind {
    IrNodeKind::Sine {
        frequency: Hertz::new(frequency).expect("finite"),
        amplitude: Amplitude::new(0.5).expect("finite"),
    }
}

/// Render one block of `frames` from a freshly prepared stream.
fn render(plan: &CompiledPlan, frames: usize) -> Vec<f32> {
    let (_control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("an admitted plan prepares");
    let mut samples = vec![0.0; frames];
    let block =
        AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono).expect("a mono block");
    renderer
        .render(block, TimedEvents::EMPTY)
        .expect("a block within the maximum renders");
    samples
}

#[test]
fn rendering_a_plan_does_not_change_the_plan() {
    // The `&self`-free signature made concrete: a kernel is handed `&PreparedNode`, so
    // the prepared table it reads is the same table afterwards. A node that rendered
    // through `&mut self` would make this untestable rather than false — there would be
    // no separate prepared data to compare.
    let plan = admit(
        &common::source_plan(sine(440.0)),
        profile(256, ChannelLayout::Mono),
    );
    let before = plan.prepared_nodes().to_vec();

    let (_control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("an admitted plan prepares");
    let mut samples = vec![0.0; 256];
    let block = AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("a mono block");
    renderer.render(block, TimedEvents::EMPTY).expect("renders");

    assert_eq!(
        renderer.plan().prepared_nodes(),
        before.as_slice(),
        "a stream rendered 256 frames and the prepared data it read is unchanged"
    );
    assert_eq!(
        plan.prepared_nodes(),
        before.as_slice(),
        "the caller's own copy of the plan is untouched"
    );
}

#[test]
fn one_plan_serves_two_independent_states() {
    // Two streams over one plan advance their own phase accumulators: the second one is
    // not carried forward by the first.
    //
    // **What this establishes, and what it does not.** Each renderer is given its own
    // `CompiledPlan`, and a plan's prepared table is a `Vec`, so cloning it copies —
    // this test on its own would also pass if the phase lived in that copied table.
    // What rules that out is the *pair*: `rendering_a_plan_does_not_change_the_plan`
    // fails the moment a kernel writes state into its prepared record, and this one
    // fails if two streams share one. Neither is the zero-copy sharing ADR-0004 clause 5
    // points at — one prepared node serving many states without copying is Phase 6's
    // voice pool, and there is no pool here to check it with.
    let plan = admit(
        &common::source_plan(sine(440.0)),
        profile(256, ChannelLayout::Mono),
    );

    let (_first_control, mut first) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("prepares");
    let (_second_control, second) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("prepares");

    // Advance only the first stream.
    let mut samples = vec![0.0; 256];
    let block = AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("a mono block");
    first.render(block, TimedEvents::EMPTY).expect("renders");
    let advanced = samples.clone();

    let mut second = second;
    let mut fresh = vec![0.0; 256];
    let block = AudioBlockMut::new(&mut fresh, 256, ChannelLayout::Mono).expect("a mono block");
    second.render(block, TimedEvents::EMPTY).expect("renders");

    assert_eq!(
        advanced, fresh,
        "two streams from one plan each start at phase zero, so their first blocks match"
    );

    // Now they diverge: only the first has history.
    let mut next = vec![0.0; 256];
    let block = AudioBlockMut::new(&mut next, 256, ChannelLayout::Mono).expect("a mono block");
    first.render(block, TimedEvents::EMPTY).expect("renders");
    assert_ne!(
        next, fresh,
        "the first stream's second block continues its own phase rather than restarting"
    );
}

#[test]
fn a_control_event_moves_one_node_state_and_leaves_the_other_alone() {
    // Two sines, one event. The compiled slot names a node instance, so exactly one
    // state moves — the property that makes a slot different from a name lookup, which
    // could match either.
    const SECOND: NodeId = NodeId::new(3);
    let ir = GraphIr::builder()
        .node(SOURCE, sine(440.0), ExecutionScope::Voice)
        .node(SECOND, sine(440.0), ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a readable plan");
    let plan = admit(&ir, profile(256, ChannelLayout::Mono));

    let first_slot = plan
        .resolve_parameter(SOURCE, parameters::SINE_FREQUENCY)
        .expect("the first sine declares a frequency");
    let second_slot = plan
        .resolve_parameter(SECOND, parameters::SINE_FREQUENCY)
        .expect("the second sine declares a frequency");
    assert_ne!(
        first_slot.index(),
        second_slot.index(),
        "two nodes of one kind are two slots, because a slot is an instance"
    );

    // Moving the *unpatched* node's frequency changes nothing that reaches the output.
    let untouched = render(&plan, 256);
    let (_control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("prepares");
    let events = [TimedEvent::new(
        EventEnvelope::new(renderer.epoch(), SampleTime::ZERO, TimeSource::Compiled),
        EventPayload::SetParameter {
            slot: second_slot,
            value: ParameterValue::new(110.0).expect("finite"),
        },
    )];
    let mut samples = vec![0.0; 256];
    let block = AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("a mono block");
    renderer
        .render(block, TimedEvents::new(&events))
        .expect("renders");
    assert_eq!(
        samples, untouched,
        "the event addressed the sine nothing is patched into, so the output is unchanged"
    );
}

#[test]
fn a_gain_reading_its_own_slot_scales_rather_than_silences() {
    // The in-place case, end to end. The arena merges a gain with its input when nothing
    // reads that input again, so the kernel is handed `InputBuffer::InPlace` — and the
    // three input states have to stay three: an in-place input treated as unpatched
    // renders silence, which is plausible audio and a silent bug.
    const GAIN: NodeId = NodeId::new(5);
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(0.5).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            GAIN,
            IrNodeKind::Gain {
                factor: Gain::new(0.5).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (GAIN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (GAIN, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a readable plan");
    let plan = admit(&ir, profile(256, ChannelLayout::Mono));

    let merged = plan.ops().iter().any(|op| match op {
        PlanOp::Node(step) => step
            .inputs()
            .first()
            .copied()
            .flatten()
            .is_some_and(|input| input == step.out()),
        PlanOp::Output { .. }
        | PlanOp::Modulate(_)
        | PlanOp::FeedbackWrite { .. }
        | PlanOp::CaptureModulation { .. } => false,
    });
    assert!(
        merged,
        "the arena should have given the gain its input's slot; without that this test \
         checks nothing about the in-place path"
    );

    // Offline, so the `Q` frames of silence ADR-0001 clause 6 primes the carry with are
    // trimmed by the alignment the offline path owns rather than counted as a result.
    let rendered = render_offline(
        plan,
        FrameCount::new(128),
        PlanPosition::ZERO,
        &[] as &[OfflineEvent],
    )
    .expect("renders");
    assert!(
        rendered.iter().all(|sample| (*sample - 0.25).abs() < 1e-6),
        "0.5 scaled by 0.5 is 0.25 on every sample, not silence"
    );
}

#[test]
fn a_widened_signal_is_copied_by_a_scheduled_kernel() {
    // ADR-0002 clause 7's operation is a node step like any other after P02-T005: it has
    // prepared data, a state record, and a kernel resolved from the same registry. What
    // it must not have is a special case in the loop.
    let plan = admit(
        &common::source_plan(IrNodeKind::Constant {
            level: Amplitude::new(0.25).expect("finite"),
        }),
        profile(256, ChannelLayout::Stereo),
    );

    let steps = plan
        .ops()
        .iter()
        .filter(|op| matches!(op, PlanOp::Node(_)))
        .count();
    assert_eq!(
        steps, 2,
        "one constant and one copy; the two output writes are the renderer's boundary"
    );
    assert_eq!(
        plan.prepared_nodes().len(),
        2,
        "the copy has prepared data of its own, so the report counts it"
    );

    let rendered = render_offline(
        plan,
        FrameCount::new(64),
        PlanPosition::ZERO,
        &[] as &[OfflineEvent],
    )
    .expect("renders");
    assert!(
        rendered
            .as_chunks::<2>()
            .0
            .iter()
            .all(|frame| (frame[0] - 0.25).abs() < 1e-6 && (frame[1] - 0.25).abs() < 1e-6),
        "both channels carry the widened signal"
    );
}

/// `P05-S001`, extended by `P05-S002`: a declared kind is named in the registry only where it
/// is declared, where its prepared data is built, and in arms that forward to the declaration.
///
/// The registry's functions match exhaustively over `IrNodeKind`, so a declared kind still
/// appears in each of them; what the declaration removes is the *fact* those arms used to
/// carry. This holds every arm of every declared kind to one of three forms: the declaration's
/// own (`Some(&NAME)`), a line inside the kind's own `prepare_<kind>` function (its
/// preparation entry, which destructures its variant), or an exact one-line forwarding arm — the declaration's descriptor,
/// or one declared field through the `Option`'s `0` fallback. An arm restating a port, a
/// control or a byte count, or forwarding through a second expression, matches none and fails
/// here; `node.rs`'s own `a_declared_kinds_registry_facts_derive_from_its_declaration` is the
/// other half, that the forwarding arms reach the declaration rather than a copy of it.
///
/// The list of declared kinds is stated here rather than read from `declaration`, so adding a
/// kind to that match without adding it here is caught by the count check below.
#[test]
fn a_declared_kind_appears_in_the_registry_only_by_deferring_to_its_declaration() {
    // The variant as it is spelled in a pattern — fieldless kinds have no `{ .. }` — and
    // the declaration constant it forwards to.
    const DECLARED: [(&str, &str); 108] = [
        ("Script { .. }", "SCRIPT"),
        ("AudioScript { .. }", "AUDIO_SCRIPT"),
        ("NoteScript { .. }", "NOTE_SCRIPT"),
        ("Lfo { .. }", "LFO"),
        ("Saw { .. }", "SAW"),
        ("VelocityScaler { .. }", "VELOCITY_SCALER"),
        ("Channel { .. }", "CHANNEL"),
        ("Mix", "MIX"),
        ("MonoSum", "MONO_SUM"),
        ("ControlSum", "CONTROL_SUM"),
        ("Balance { .. }", "BALANCE"),
        ("Trim { .. }", "TRIM"),
        ("MasterGain { .. }", "MASTER_GAIN"),
        ("Send { .. }", "SEND"),
        ("PostFaderSend { .. }", "POST_FADER_SEND"),
        ("SoftClip", "SOFT_CLIP"),
        ("Waveshaper { .. }", "WAVESHAPER"),
        ("Phaser { .. }", "PHASER"),
        ("Univibe { .. }", "UNIVIBE"),
        ("Flanger { .. }", "FLANGER"),
        ("EnsembleChorus { .. }", "ENSEMBLE_CHORUS"),
        ("TransientShaper { .. }", "TRANSIENT_SHAPER"),
        ("CrossoverSplitter { .. }", "CROSSOVER_SPLITTER"),
        ("FrequencyShifter { .. }", "FREQUENCY_SHIFTER"),
        ("ModalResonator { .. }", "MODAL_RESONATOR"),
        ("BbdDelay { .. }", "BBD_DELAY"),
        ("Reverb { .. }", "REVERB"),
        ("Chorus { .. }", "CHORUS"),
        ("Eq { .. }", "EQ"),
        ("Limiter { .. }", "LIMITER"),
        ("ReverseGateReverb { .. }", "REVERSE_GATE_REVERB"),
        ("GranularFx { .. }", "GRANULAR_FX"),
        ("ShimmerReverb { .. }", "SHIMMER_REVERB"),
        ("Convolver { .. }", "CONVOLVER"),
        ("PhaseVocoder { .. }", "PHASE_VOCODER"),
        ("SpectralBlur { .. }", "SPECTRAL_BLUR"),
        ("Vocoder { .. }", "VOCODER"),
        ("BodyResonance { .. }", "BODY_RESONANCE"),
        ("VectorMixer { .. }", "VECTOR_MIXER"),
        ("LadderFilter { .. }", "LADDER_FILTER"),
        ("FormantFilter { .. }", "FORMANT_FILTER"),
        ("DriftGenerator { .. }", "DRIFT_GENERATOR"),
        ("SubOscillator { .. }", "SUB_OSCILLATOR"),
        ("AdditiveOsc { .. }", "ADDITIVE_OSC"),
        ("AmFormant { .. }", "AM_FORMANT"),
        ("RingMod { .. }", "RING_MOD"),
        ("Noise { .. }", "NOISE"),
        ("Mixer { .. }", "MIXER"),
        ("ControlMixer { .. }", "CONTROL_MIXER"),
        ("AudioInput { .. }", "AUDIO_INPUT"),
        ("Wavetable { .. }", "WAVETABLE"),
        ("Mseg { .. }", "MSEG"),
        ("MechanicalNoise { .. }", "MECHANICAL_NOISE"),
        ("KineticModulator { .. }", "KINETIC_MODULATOR"),
        ("Fooglers { .. }", "FOOGLERS"),
        ("LaSynth { .. }", "LA_SYNTH"),
        ("PadSynth { .. }", "PAD_SYNTH"),
        ("ChaoticOsc { .. }", "CHAOTIC_OSC"),
        ("MathOscillator { .. }", "MATH_OSCILLATOR"),
        ("BeatDetector { .. }", "BEAT_DETECTOR"),
        ("PitchTracker { .. }", "PITCH_TRACKER"),
        ("KeyboardPanner { .. }", "KEYBOARD_PANNER"),
        ("FractalOsc { .. }", "FRACTAL_OSC"),
        ("Euclidean { .. }", "EUCLIDEAN"),
        ("RandomGates { .. }", "RANDOM_GATES"),
        ("TuringMachine { .. }", "TURING_MACHINE"),
        ("GranularOsc { .. }", "GRANULAR_OSC"),
        ("VocalTract { .. }", "VOCAL_TRACT"),
        ("SpatialPanner { .. }", "SPATIAL_PANNER"),
        ("Fof { .. }", "FOF"),
        ("VoiceSynth { .. }", "VOICE_SYNTH"),
        ("SidOscillator { .. }", "SID_OSCILLATOR"),
        ("Oscillator { .. }", "OSCILLATOR"),
        ("MultimodeFilter { .. }", "MULTIMODE_FILTER"),
        ("EnvelopeFollower { .. }", "ENVELOPE_FOLLOWER"),
        ("MidSide { .. }", "MID_SIDE"),
        ("TiltEq { .. }", "TILT_EQ"),
        ("HardClamp", "HARD_CLAMP"),
        ("Distortion { .. }", "DISTORTION"),
        ("HardClipDistortion { .. }", "HARD_CLIP_DISTORTION"),
        ("TubeDistortion { .. }", "TUBE_DISTORTION"),
        ("FoldbackDistortion { .. }", "FOLDBACK_DISTORTION"),
        ("BitcrushDistortion { .. }", "BITCRUSH_DISTORTION"),
        ("VariableDistortion { .. }", "VARIABLE_CLIP_DISTORTION"),
        ("Delay { .. }", "DELAY"),
        ("Latency { .. }", "LATENCY"),
        ("Compressor { .. }", "COMPRESSOR"),
        ("FeedbackDelay", "FEEDBACK_DELAY"),
        ("Sampler { .. }", "SAMPLER"),
        ("NoteSampler { .. }", "NOTE_SAMPLER"),
        ("Envelope { .. }", "ENVELOPE"),
        ("AuxEnvelope { .. }", "AUX_ENVELOPE"),
        ("Sine { .. }", "SINE"),
        ("Silence", "SILENCE"),
        ("Constant { .. }", "CONSTANT"),
        ("ControlConstant { .. }", "CONTROL_CONSTANT"),
        ("TransportClock { .. }", "TRANSPORT_CLOCK"),
        ("Impulse { .. }", "IMPULSE"),
        ("Amplifier", "AMPLIFIER"),
        ("VoiceAmplifier { .. }", "VOICE_AMPLIFIER"),
        ("VoiceOutput { .. }", "VOICE_OUTPUT"),
        ("StereoMonitor", "STEREO_MONITOR"),
        ("StereoToMono", "STEREO_TO_MONO"),
        ("StereoVelocityScaler { .. }", "STEREO_VELOCITY_SCALER"),
        ("LaneGate { .. }", "LANE_GATE"),
        ("Monitor", "MONITOR"),
        ("Gain { .. }", "GAIN"),
        ("Filter { .. }", "FILTER"),
    ];

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/node.rs");
    let source = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    // Production code only: the test module names kinds freely.
    let production = source.split("#[cfg(test)]").next().unwrap_or("");
    // Each kind's own `prepare_<kind>` and `timing_<kind>` functions, by line range: the two
    // places a declared kind's variant may be destructured into a fact, because each *is* an
    // entry of the declaration — its preparation, and since `P08-S003` its timing
    // (`SOUND-INV-033`). A range runs from the signature to the first bare `}` at column
    // zero, so an exemption cannot leak into another function — and it is keyed by the
    // kind's name, so one kind's variant inside another kind's entry is caught. The
    // registry's `prepare` and `timing_of` themselves get no exemption: they forward.
    let lines: Vec<&str> = production.lines().collect();
    let entry_range = |prefix: &str, name: &str| -> Option<std::ops::RangeInclusive<usize>> {
        let signature = format!("fn {prefix}{}(", name.to_ascii_lowercase());
        let start = lines.iter().position(|line| line.starts_with(&signature))?;
        let end = lines
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, line)| **line == "}")?
            .0;
        Some(start..=end)
    };
    let declared_arms = production
        .lines()
        .filter(|line| line.trim().ends_with("),") && line.contains("=> Some(&"))
        .count();
    assert_eq!(
        declared_arms,
        DECLARED.len(),
        "`declaration` has {declared_arms} arms and this scan knows {}; declare the kind here too",
        DECLARED.len()
    );

    let mut offending = Vec::new();
    for (pattern, constant) in DECLARED {
        let name = pattern.split(' ').next().unwrap_or(pattern);
        let variant = format!("IrNodeKind::{name}");
        let arm = format!("IrNodeKind::{pattern} =>");
        let declares = format!("{arm} Some(&{constant}),");
        let descriptor = format!("{arm} declared.map(NodeDeclaration::descriptor),");
        let field_prefix = format!("{arm} return declared.map_or(0, |d| d.");
        let mut seen = 0;
        for (index, line) in production.lines().enumerate() {
            let trimmed = line.trim();
            let mentions_variant = trimmed.match_indices(&variant).any(|(start, _)| {
                !trimmed[start + variant.len()..]
                    .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            });
            if trimmed.starts_with("//") || !mentions_variant {
                continue;
            }
            seen += 1;
            // A kind's own `prepare_<kind>` function destructures its variant into its
            // prepared record, and is the only place allowed to hold that fact. The
            // exemption is by **position** — inside that function — not by what the line
            // says: an earlier revision accepted any line mentioning `PreparedNode::`, which
            // a trailing comment could supply, and an independent review found it.
            // Both sampler roles use the same preparation law. Only that
            // explicitly named entry may destructure the direct role too.
            let preparation_name = if name == "NoteSampler" {
                "Sampler"
            } else {
                name
            };
            let prepares = entry_range("prepare_", preparation_name)
                .is_some_and(|range| range.contains(&index))
                || entry_range("timing_", name).is_some_and(|range| range.contains(&index));
            let field_forward = trimmed
                .strip_prefix(field_prefix.as_str())
                .and_then(|rest| rest.strip_suffix("),"))
                .is_some_and(|field| {
                    !field.is_empty() && field.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                });
            if !(trimmed == declares || prepares || trimmed == descriptor || field_forward) {
                offending.push(format!("{}:{} {trimmed}", path.display(), index + 1));
            }
        }
        assert!(
            seen >= 3,
            "the scan expects {name}'s declaration, `prepare_*` destructure and at least one forwarding \
             arm; it found {seen} mentions, so it is reading the wrong file or the shape moved"
        );
    }
    assert!(
        offending.is_empty(),
        "an arm of a declared kind must forward to its declaration rather than restate a fact:\n  {}",
        offending.join("\n  ")
    );
}

/// `P05-S006`: what discovery says a kind's ports are is what the compiler validates against.
///
/// Both surfaces derive from one declaration, and this is the check across the crate's
/// public boundary that they still agree: for every catalog entry, the port set the
/// compiler's own `ports` reports for that kind — looked up by the catalog's stable
/// identity, never its label — equals the catalog's, field by field. The output node has
/// no catalog entry, because it has no declaration.
#[test]
fn discovery_and_validation_describe_the_same_ports() {
    use perty_engine::node::{NodeKindId, PortDescription, catalog, kind_id, ports};
    use perty_engine::quantities::{CutoffFrequency, Resonance, Seconds};

    let sample = |id: NodeKindId| -> IrNodeKind {
        match id {
            NodeKindId::Script | NodeKindId::AudioScript | NodeKindId::NoteScript => {
                let mut identity = perty_engine::script::ScriptIdentity::new(
                    NodeId::new(999),
                    perty_engine::script::ScriptStateId::new(1),
                    perty_engine::script::ProjectSeed::new(1),
                );
                let rate = perty_engine::quantities::SampleRate::new(48000.0).expect("rate");
                let program = if id == NodeKindId::NoteScript {
                    identity.compile_note("out.pitch = note_pitch", rate, &[])
                } else if id == NodeKindId::AudioScript {
                    identity.compile_audio("out = 0", rate, ChannelLayout::Mono, &[])
                } else {
                    identity.compile_control("out = 0", rate, &[])
                }
                .expect("program");
                GraphIr::builder()
                    .script(
                        program,
                        perty_engine::ir::ExecutionScope::InstrumentInstance,
                    )
                    .build()
                    .expect("IR")
                    .nodes()
                    .first()
                    .expect("node")
                    .kind()
            }
            NodeKindId::ModWheel => IrNodeKind::Controller {
                kind: perty_engine::controller::ControllerKind::ModWheel,
            },
            NodeKindId::Aftertouch => IrNodeKind::Controller {
                kind: perty_engine::controller::ControllerKind::Aftertouch,
            },
            NodeKindId::PitchBend => IrNodeKind::Controller {
                kind: perty_engine::controller::ControllerKind::PitchBend,
            },
            NodeKindId::MidiCc => IrNodeKind::Controller {
                kind: perty_engine::controller::ControllerKind::MidiCc(
                    perty_engine::controller::MidiCcNumber::new(2).expect("CC"),
                ),
            },
            NodeKindId::Velocity => IrNodeKind::NoteSource {
                kind: perty_engine::controller::NoteSource::Velocity,
            },
            NodeKindId::NoteNumber => IrNodeKind::NoteSource {
                kind: perty_engine::controller::NoteSource::NoteNumber,
            },
            NodeKindId::PolyPressure => IrNodeKind::NoteSource {
                kind: perty_engine::controller::NoteSource::Pressure,
            },
            NodeKindId::ReleaseVelocity => IrNodeKind::NoteSource {
                kind: perty_engine::controller::NoteSource::ReleaseVelocity,
            },

            NodeKindId::Silence => IrNodeKind::Silence,
            NodeKindId::Constant => IrNodeKind::Constant {
                level: Amplitude::new(0.5).expect("finite"),
            },
            NodeKindId::ControlConstant => IrNodeKind::ControlConstant {
                value: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::TransportClock => IrNodeKind::TransportClock {
                source: perty_engine::ir::TransportClockSource::BeatPhase,
                tempo: perty_engine::tempo::Bpm::DEFAULT,
                bar_beats: perty_engine::ir::BarBeats::FOUR_FOUR,
            },
            NodeKindId::Impulse => IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            NodeKindId::Sine => sine(440.0),
            NodeKindId::Saw => IrNodeKind::Saw {
                frequency: Hertz::new(440.0).expect("finite"),
                amplitude: Amplitude::new(0.5).expect("finite"),
            },
            NodeKindId::Gain => IrNodeKind::Gain {
                factor: Gain::new(0.5).expect("finite"),
            },
            NodeKindId::Amplifier => IrNodeKind::Amplifier,
            NodeKindId::VelocityScaler => IrNodeKind::VelocityScaler {
                sensitivity: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::Channel => IrNodeKind::Channel {
                fader: Amplitude::UNITY,
                pan: perty_engine::controller::BipolarValue::ZERO,
                muted: false,
            },
            NodeKindId::Mix => IrNodeKind::Mix,
            NodeKindId::MonoSum => IrNodeKind::MonoSum,
            NodeKindId::ControlSum => IrNodeKind::ControlSum,
            NodeKindId::Balance => IrNodeKind::Balance {
                level: Amplitude::UNITY,
                pan: perty_engine::controller::BipolarValue::ZERO,
                muted: false,
            },
            NodeKindId::Trim => IrNodeKind::Trim {
                level: Amplitude::UNITY,
            },
            NodeKindId::MasterGain => IrNodeKind::MasterGain {
                level: Amplitude::UNITY,
            },
            NodeKindId::Send => IrNodeKind::Send {
                level: Amplitude::UNITY,
                muted: false,
            },
            NodeKindId::PostFaderSend => IrNodeKind::PostFaderSend {
                fader: Amplitude::UNITY,
                pan: perty_engine::controller::BipolarValue::ZERO,
                muted: false,
                level: Amplitude::UNITY,
            },
            NodeKindId::SoftClip => IrNodeKind::SoftClip,
            NodeKindId::Waveshaper => IrNodeKind::Waveshaper {
                settings: perty_engine::inserts::WaveshaperSettings {
                    curve: perty_engine::inserts::WaveshaperCurve::SineFold,
                    drive: perty_engine::quantities::NormalizedValue::new(0.65).unwrap(),
                    bias: perty_engine::controller::BipolarValue::new(-0.1).unwrap(),
                    symmetry: perty_engine::controller::BipolarValue::new(0.3).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                },
            },
            NodeKindId::Phaser => IrNodeKind::Phaser {
                settings: perty_engine::inserts::PhaserSettings {
                    rate: perty_engine::quantities::Hertz::new(0.45).unwrap(),
                    depth: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                    feedback: perty_engine::controller::BipolarValue::new(-0.4).unwrap(),
                    center_freq: perty_engine::quantities::Hertz::new(1234.5).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.65).unwrap(),
                },
            },
            NodeKindId::Univibe => IrNodeKind::Univibe {
                settings: perty_engine::inserts::UnivibeSettings {
                    rate: perty_engine::quantities::Hertz::new(1.2).unwrap(),
                    depth: perty_engine::quantities::NormalizedValue::new(0.85).unwrap(),
                    feedback: perty_engine::quantities::NormalizedValue::new(0.6).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.75).unwrap(),
                },
            },
            NodeKindId::Flanger => IrNodeKind::Flanger {
                settings: perty_engine::inserts::FlangerSettings {
                    rate: perty_engine::quantities::Hertz::new(1.1).unwrap(),
                    depth: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                    feedback: perty_engine::controller::BipolarValue::new(-0.55).unwrap(),
                    delay: perty_engine::quantities::Milliseconds::new(2.3).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                },
            },
            NodeKindId::EnsembleChorus => IrNodeKind::EnsembleChorus {
                settings: perty_engine::inserts::EnsembleChorusSettings {
                    rate: perty_engine::quantities::Hertz::new(0.65).unwrap(),
                    depth: perty_engine::quantities::Milliseconds::new(1.7).unwrap(),
                    base_delay: perty_engine::quantities::Milliseconds::new(15.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    tone: perty_engine::quantities::NormalizedValue::new(0.67).unwrap(),
                    noise: perty_engine::quantities::NormalizedValue::new(0.2).unwrap(),
                    stereo_width: perty_engine::quantities::NormalizedValue::new(0.75).unwrap(),
                    voices: perty_engine::inserts::NodeVoiceCount::DUAL,
                },
            },
            NodeKindId::TransientShaper => IrNodeKind::TransientShaper {
                settings: perty_engine::inserts::TransientShaperSettings {
                    attack: perty_engine::quantities::Decibels::new(0.0).unwrap(),
                    sustain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
                    sensitivity: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    window: perty_engine::quantities::Milliseconds::new(10.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::CrossoverSplitter => IrNodeKind::CrossoverSplitter {
                settings: perty_engine::inserts::CrossoverSplitterSettings {
                    frequency: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
                    low_gain: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    high_gain: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::FrequencyShifter => IrNodeKind::FrequencyShifter {
                settings: perty_engine::inserts::FrequencyShifterSettings {
                    shift: perty_engine::quantities::Hertz::new(0.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    mode: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                },
            },
            NodeKindId::ModalResonator => IrNodeKind::ModalResonator {
                settings: perty_engine::inserts::ModalResonatorSettings {
                    base_note: perty_engine::quantities::MidiNote::new(60).unwrap(),
                    spread: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    modes: perty_engine::inserts::NodeVoiceCount::new(8),
                    decay: perty_engine::quantities::NormalizedValue::new(0.6).unwrap(),
                    brightness: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::BbdDelay => IrNodeKind::BbdDelay {
                settings: perty_engine::inserts::BbdDelaySettings {
                    time: perty_engine::quantities::Seconds::new(0.3).unwrap(),
                    feedback: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    tone: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    wow_flutter: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    clock_noise: perty_engine::quantities::NormalizedValue::new(0.2).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                },
            },
            NodeKindId::Reverb => IrNodeKind::Reverb {
                settings: perty_engine::inserts::ReverbSettings {
                    room_size: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    pre_delay: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                    damping: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    width: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    decay: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    diffusion: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    low_cut: perty_engine::quantities::Hertz::new(80.0).unwrap(),
                },
            },
            NodeKindId::Chorus => IrNodeKind::Chorus {
                settings: perty_engine::inserts::ChorusSettings {
                    rate: perty_engine::quantities::Hertz::new(0.5).unwrap(),
                    depth: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    voices: perty_engine::inserts::NodeVoiceCount::new(2),
                },
            },
            NodeKindId::Eq => IrNodeKind::Eq {
                settings: perty_engine::inserts::EqSettings {
                    low_frequency: perty_engine::quantities::Hertz::new(200.0).unwrap(),
                    low_gain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
                    mid_frequency: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
                    mid_gain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
                    mid_q: perty_engine::quantities::Resonance::new(1.0).unwrap(),
                    high_frequency: perty_engine::quantities::Hertz::new(4000.0).unwrap(),
                    high_gain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::Limiter => IrNodeKind::Limiter {
                settings: perty_engine::inserts::LimiterSettings {
                    ceiling: perty_engine::quantities::Decibels::new(-0.3).unwrap(),
                    look_ahead: perty_engine::quantities::Milliseconds::new(3.0).unwrap(),
                    release: perty_engine::quantities::Milliseconds::new(100.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::ReverseGateReverb => IrNodeKind::ReverseGateReverb {
                settings: perty_engine::inserts::ReverseGateReverbSettings {
                    window: perty_engine::quantities::Milliseconds::new(600.0).unwrap(),
                    mode: perty_engine::inserts::ReverseGateMode::Reverse,
                    trigger: perty_engine::inserts::ReverseGateTrigger::Periodic,
                    threshold: perty_engine::quantities::Decibels::new(-24.0).unwrap(),
                    gate_time: perty_engine::quantities::Milliseconds::new(120.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::GranularFx => IrNodeKind::GranularFx {
                settings: perty_engine::inserts::GranularFxSettings {
                    buffer: perty_engine::quantities::Seconds::new(2.0).unwrap(),
                    grain_size: perty_engine::quantities::Milliseconds::new(40.0).unwrap(),
                    density: perty_engine::quantities::NormalizedValue::new(0.6).unwrap(),
                    position: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    pos_spread: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    pitch_spread: perty_engine::quantities::NormalizedValue::new(0.2).unwrap(),
                    pan_spread: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    freeze: false,
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::ShimmerReverb => IrNodeKind::ShimmerReverb {
                settings: perty_engine::inserts::ShimmerReverbSettings {
                    room_size: perty_engine::quantities::NormalizedValue::new(0.6).unwrap(),
                    decay: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    damping: perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),
                    pre_delay: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                    pitch: perty_engine::quantities::Semitones::new(12.0).unwrap(),
                    shimmer: perty_engine::quantities::NormalizedValue::new(0.35).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),
                },
            },
            NodeKindId::Convolver => IrNodeKind::Convolver {
                settings: perty_engine::inserts::ConvolverSettings {
                    ir_type: perty_engine::inserts::ImpulseResponse::Plate,
                    mix: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    pre_delay: perty_engine::quantities::Milliseconds::new(0.0).unwrap(),
                    decay: perty_engine::inserts::ConvolverDecay::FULL,
                    brightness: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                    dynamic: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                },
            },
            NodeKindId::PhaseVocoder => IrNodeKind::PhaseVocoder {
                settings: perty_engine::inserts::PhaseVocoderSettings {
                    fft_size: perty_engine::inserts::FftSizeOption::Fft1024,
                    mix: perty_engine::quantities::NormalizedValue::MAX,
                    freeze: false,
                    pitch_shift: perty_engine::quantities::Semitones::new(0.0).unwrap(),
                },
            },
            NodeKindId::SpectralBlur => IrNodeKind::SpectralBlur {
                settings: perty_engine::inserts::SpectralBlurSettings {
                    fft_size: perty_engine::inserts::FftSizeOption::Fft1024,
                    mix: perty_engine::quantities::NormalizedValue::MAX,
                    freeze: false,
                    blur_time: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    blur_freq: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                },
            },
            NodeKindId::Vocoder => IrNodeKind::Vocoder {
                settings: perty_engine::inserts::VocoderSettings {
                    order: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    window_size: perty_engine::quantities::Milliseconds::new(20.0).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::BodyResonance => IrNodeKind::BodyResonance {
                settings: perty_engine::voice::BodyResonanceSettings {
                    freq: perty_engine::quantities::Hertz::new(200.0).unwrap(),
                    resonance: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    size: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    bright: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                },
            },
            NodeKindId::VectorMixer => IrNodeKind::VectorMixer {
                x: perty_engine::controller::BipolarValue::CENTER,
                y: perty_engine::controller::BipolarValue::CENTER,
            },
            NodeKindId::LadderFilter => IrNodeKind::LadderFilter {
                settings: perty_engine::voice::LadderFilterSettings {
                    cutoff: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
                    resonance: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    drive: perty_engine::quantities::Gain::new(1.0).unwrap(),
                },
            },
            NodeKindId::FormantFilter => IrNodeKind::FormantFilter {
                settings: perty_engine::voice::FormantFilterSettings {
                    vowel: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    cutoff: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
                    resonance: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::DriftGenerator => IrNodeKind::DriftGenerator {
                settings: perty_engine::voice::DriftGeneratorSettings {
                    seed: perty_engine::voice::VoiceNoiseSeed::from_identity(1),
                    rate: perty_engine::quantities::Hertz::new(0.2).unwrap(),
                    depth: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    smoothness: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                },
            },
            NodeKindId::SubOscillator => IrNodeKind::SubOscillator {
                settings: perty_engine::voice::SubOscillatorSettings {
                    waveform: perty_engine::voice::SubOscWaveform::Square,
                    octave: perty_engine::voice::SubOscOctave::MinusOne,
                    level: perty_engine::quantities::Gain::new(0.5).unwrap(),
                    glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                },
            },
            NodeKindId::AdditiveOsc => IrNodeKind::AdditiveOsc {
                settings: perty_engine::voice::AdditiveOscSettings {
                    tilt: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    odd_even: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    brightness: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    stretch: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    randomize: perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                },
            },
            NodeKindId::AmFormant => IrNodeKind::AmFormant {
                settings: perty_engine::voice::AmFormantSettings {
                    vowel: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    carrier_ratio: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    depth: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                },
            },
            NodeKindId::RingMod => IrNodeKind::RingMod {
                settings: perty_engine::voice::RingModSettings {
                    carrier_freq: perty_engine::quantities::Hertz::new(440.0).unwrap(),
                    carrier_wave: perty_engine::voice::Waveform::Sine,
                    mix: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    freq_ratio: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    key_track: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                },
            },
            NodeKindId::Noise => IrNodeKind::Noise {
                settings: perty_engine::voice::NoiseSettings {
                    color: perty_engine::voice::NoiseColor::Pink,
                    seed: perty_engine::voice::VoiceNoiseSeed::new(1),
                    level: perty_engine::quantities::Gain::new(1.0).unwrap(),
                },
            },
            NodeKindId::Mixer => IrNodeKind::Mixer {
                settings: perty_engine::voice::MixerSettings {
                    input_levels: [perty_engine::quantities::Gain::new(1.0).unwrap(); 8],
                    master: perty_engine::quantities::Gain::new(1.0).unwrap(),
                    mute: false,
                    limiter_enabled: false,
                },
            },
            NodeKindId::ControlMixer => IrNodeKind::ControlMixer {
                settings: perty_engine::voice::MixerSettings {
                    input_levels: [perty_engine::quantities::Gain::new(1.0).unwrap(); 8],
                    master: perty_engine::quantities::Gain::new(1.0).unwrap(),
                    mute: false,
                    limiter_enabled: false,
                },
            },
            NodeKindId::AudioInput => IrNodeKind::AudioInput {
                settings: perty_engine::quantities::Gain::new(1.0).unwrap(),
            },
            NodeKindId::Wavetable => IrNodeKind::Wavetable {
                settings: perty_engine::voice::WavetableSettings {
                    bank: perty_engine::voice::WaveBank::Basic,
                    position: perty_engine::quantities::NormalizedValue::ZERO,
                    detune: perty_engine::quantities::PitchCents::new(0.0).unwrap(),
                    octave: perty_engine::quantities::Semitones::new(0.0).unwrap(),
                    level: perty_engine::quantities::Gain::new(1.0).unwrap(),
                    glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                },
            },
            NodeKindId::Mseg => IrNodeKind::Mseg {
                settings: perty_engine::voice::MsegSettings {
                    segments: [perty_engine::voice::MsegSegment {
                        time: perty_engine::quantities::Seconds::new(0.01).unwrap(),
                        target: perty_engine::quantities::NormalizedValue::MAX,
                        curve: perty_engine::controller::BipolarValue::ZERO,
                    }; 16],
                    active: perty_engine::voice::StepCount::new(4),
                    sustain: perty_engine::voice::MsegSlot::new(2).unwrap(),
                    loop_start: perty_engine::voice::MsegSlot::new(0).unwrap(),
                    loop_end: perty_engine::voice::MsegSlot::new(1).unwrap(),
                    loop_enabled: false,
                    scale: perty_engine::voice::EnvelopeTimeScale::UNITY,
                },
            },
            NodeKindId::MechanicalNoise => IrNodeKind::MechanicalNoise {
                settings: perty_engine::voice::MechanicalNoiseSettings {
                    seed: perty_engine::voice::VoiceNoiseSeed::from_identity(1),
                    noise_type: perty_engine::voice::MechanicalNoiseType::KeyDown,
                    duration: perty_engine::quantities::Milliseconds::new(10.0).unwrap(),
                    cutoff: perty_engine::quantities::Hertz::new(3000.0).unwrap(),
                    vel_sens: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    level: perty_engine::quantities::Gain::new(0.1).unwrap(),
                },
            },
            NodeKindId::KineticModulator => IrNodeKind::KineticModulator {
                settings: perty_engine::voice::KineticModulatorSettings {
                    duration: perty_engine::quantities::Seconds::new(0.5).unwrap(),
                    curve: perty_engine::voice::EasingCurve::CubicOut,
                    overshoot: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    loop_mode: perty_engine::voice::KineticLoopMode::OneShot,
                    bipolar: false,
                    retrigger: true,
                },
            },
            NodeKindId::Fooglers => IrNodeKind::Fooglers {
                settings: perty_engine::voice::FooglersSettings {
                    tap1: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    tap2: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    feedback: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                    damping: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                },
            },
            NodeKindId::LaSynth => IrNodeKind::LaSynth {
                settings: perty_engine::voice::LaSynthSettings {
                    attack_type: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    attack_time: perty_engine::quantities::Milliseconds::new(30.0).unwrap(),
                    attack_level: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    x_fade_time: perty_engine::quantities::Milliseconds::new(50.0).unwrap(),
                    brightness: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                },
            },
            NodeKindId::PadSynth => IrNodeKind::PadSynth {
                settings: perty_engine::voice::PadSynthSettings {
                    bandwidth: perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),
                    tilt: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    detune: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    base_freq: perty_engine::quantities::Hertz::new(261.63).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                },
            },
            NodeKindId::ChaoticOsc => IrNodeKind::ChaoticOsc {
                settings: perty_engine::voice::ChaoticOscSettings {
                    system: perty_engine::voice::ChaoticSystem::Rossler,
                    rate: perty_engine::quantities::Hertz::new(1.0).unwrap(),
                    chaos: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    depth: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::MathOscillator => IrNodeKind::MathOscillator {
                settings: perty_engine::voice::MathOscillatorSettings {
                    algorithm: perty_engine::voice::MathAlgo::SineFM,
                    frequency: perty_engine::quantities::Hertz::new(440.0).unwrap(),
                    param_a: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    param_b: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    param_c: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    level: perty_engine::quantities::Gain::new(1.0).unwrap(),
                    glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                },
            },
            NodeKindId::BeatDetector => IrNodeKind::BeatDetector {
                settings: perty_engine::voice::BeatDetectorSettings {
                    sensitivity: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    filter_freq: perty_engine::quantities::Hertz::new(150.0).unwrap(),
                    hold_time: perty_engine::quantities::Milliseconds::new(50.0).unwrap(),
                },
            },
            NodeKindId::PitchTracker => IrNodeKind::PitchTracker {
                settings: perty_engine::voice::PitchTrackerSettings {
                    sensitivity: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    min_freq: perty_engine::quantities::Hertz::new(50.0).unwrap(),
                    max_freq: perty_engine::quantities::Hertz::new(2000.0).unwrap(),
                    smoothing: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                },
            },
            NodeKindId::KeyboardPanner => IrNodeKind::KeyboardPanner {
                settings: perty_engine::voice::KeyboardPannerSettings {
                    spread: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    center: perty_engine::quantities::MidiNote::new(60).unwrap(),
                    curve: perty_engine::controller::BipolarValue::new(0.0).unwrap(),
                    invert: perty_engine::voice::Polarity::Normal,
                },
            },
            NodeKindId::FractalOsc => IrNodeKind::FractalOsc {
                settings: perty_engine::voice::FractalOscSettings {
                    roughness: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    spacing: perty_engine::quantities::NormalizedValue::new(0.11).unwrap(),
                    dispersion: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    spread: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                },
            },
            NodeKindId::Euclidean => IrNodeKind::Euclidean {
                settings: perty_engine::voice::EuclideanSettings {
                    tempo: perty_engine::tempo::Bpm::DEFAULT,
                    steps: perty_engine::voice::StepCount::new(16),
                    pulses: perty_engine::voice::StepCount::new(4),
                    rotation: perty_engine::voice::StepCount::new(0),
                    swing: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                },
            },
            NodeKindId::RandomGates => IrNodeKind::RandomGates {
                settings: perty_engine::voice::RandomGatesSettings {
                    tempo: perty_engine::tempo::Bpm::DEFAULT,
                    density: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    seed: perty_engine::voice::VoiceNoiseSeed::new(42),
                    burst: perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),
                    gate_len: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                },
            },
            NodeKindId::TuringMachine => IrNodeKind::TuringMachine {
                settings: perty_engine::voice::TuringMachineSettings {
                    tempo: perty_engine::tempo::Bpm::DEFAULT,
                    mutation: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    range: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    scale: perty_engine::voice::TuringScale::Chromatic,
                    length: perty_engine::voice::StepCount::new(16),
                },
            },
            NodeKindId::GranularOsc => IrNodeKind::GranularOsc {
                settings: perty_engine::voice::GranularOscSettings {
                    grain_size: perty_engine::quantities::Milliseconds::new(50.0).unwrap(),
                    density: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    position: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    pos_spread: perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),
                    pitch_spread: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    pan_spread: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    freeze: false,
                    window: perty_engine::voice::GrainWindow::Hann,
                    source: perty_engine::voice::GrainSource::Saw,
                    level: perty_engine::quantities::Gain::new(1.0).unwrap(),
                    glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                },
            },
            NodeKindId::VocalTract => IrNodeKind::VocalTract {
                settings: perty_engine::voice::VocalTractSettings {
                    tongue: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    constriction: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    lips: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    length: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    nasality: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    breathiness: perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                },
            },
            NodeKindId::SpatialPanner => IrNodeKind::SpatialPanner {
                settings: perty_engine::voice::SpatialPannerSettings {
                    x: perty_engine::controller::BipolarValue::new(0.0).unwrap(),
                    y: perty_engine::controller::BipolarValue::new(0.4).unwrap(),
                    z: perty_engine::controller::BipolarValue::new(0.0).unwrap(),
                    diffusion: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    er_level: perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),
                    direct_level: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                    absorption: perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),
                    air_absorption: perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),
                    distance: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
                },
            },
            NodeKindId::Fof => IrNodeKind::Fof {
                settings: perty_engine::voice::FofSettings {
                    vowel: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    formant_shift: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    skirt: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
                    bandwidth: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    breathiness: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    vibrato_rate: perty_engine::quantities::Hertz::new(5.5).unwrap(),
                    vibrato_depth: perty_engine::quantities::PitchCents::new(0.0).unwrap(),
                    unison_voices: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    unison_detune: perty_engine::quantities::PitchCents::new(15.0).unwrap(),
                    unison_spread: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                },
            },
            NodeKindId::VoiceSynth => IrNodeKind::VoiceSynth {
                settings: perty_engine::voice::VoiceSynthSettings {
                    vowel: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    formant_shift: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    breathiness: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    open_quotient: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    tilt: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    vibrato_rate: perty_engine::quantities::Hertz::new(5.5).unwrap(),
                    vibrato_depth: perty_engine::quantities::PitchCents::new(0.0).unwrap(),
                    unison_voices: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
                    unison_detune: perty_engine::quantities::PitchCents::new(15.0).unwrap(),
                    unison_spread: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
                    level: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
                },
            },
            NodeKindId::SidOscillator => IrNodeKind::SidOscillator {
                settings: perty_engine::voice::SidOscillatorSettings {
                    noise_seed: perty_engine::voice::SidNoiseSeed::DEFAULT,
                    freq_reg: perty_engine::voice::SidFrequencyRegister::DEFAULT,
                    pw_reg: perty_engine::voice::SidPulseWidthRegister::DEFAULT,
                    seq_len: perty_engine::voice::SidSequenceLength::DEFAULT,
                    seq_rate: perty_engine::voice::SidSequenceRate::DEFAULT,
                    waveform_steps: [perty_engine::voice::SidWaveformMask::DEFAULT; 16],
                    seq_freq_mask: perty_engine::voice::SidFrequencyMask::DEFAULT,
                    frequency_steps: [perty_engine::voice::SidFrequencyRegister::DEFAULT; 16],
                    triangle: false,
                    sawtooth: true,
                    pulse: false,
                    noise: false,
                    track_pitch: true,
                    test: false,
                    ring_mod: false,
                    hard_sync: false,
                    model: perty_engine::voice::SidModel::Mos6581,
                    clock: perty_engine::voice::SidClock::Pal,
                    quality: perty_engine::voice::SidQuality::Fast,
                    dc_block: true,
                    level: perty_engine::quantities::Gain::new(1.0).unwrap(),
                    glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
                    seq_loop: false,
                },
            },
            NodeKindId::Oscillator => IrNodeKind::Oscillator {
                settings: perty_engine::voice::OscillatorSettings {
                    waveform: perty_engine::voice::OscillatorWaveform::Sawtooth,
                    frequency: perty_engine::quantities::Hertz::A4,
                    detune: perty_engine::quantities::PitchCents::ZERO,
                    octave: perty_engine::quantities::Semitones::ZERO,
                    pulse_width: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    level: perty_engine::quantities::Gain::UNITY,
                    phase: perty_engine::quantities::NormalizedValue::ZERO,
                    fm_mode: perty_engine::voice::OscillatorFmMode::Exponential,
                    fm_amount: perty_engine::controller::BipolarValue::MAX,
                    unison_voices: perty_engine::voice::OscillatorUnisonCount::ONE,
                    unison_detune: perty_engine::quantities::PitchCents::new(10.0).unwrap(),
                    unison_spread: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                    unison_phase_random: perty_engine::quantities::NormalizedValue::ZERO,
                    cross_mod_amount: perty_engine::quantities::NormalizedValue::ZERO,
                    anti_alias: perty_engine::voice::OscillatorAntiAlias::PolyBlep,
                    glide_time: perty_engine::quantities::Seconds::ZERO,
                    seed: perty_engine::voice::VoiceNoiseSeed::from_identity(1),
                },
            },
            NodeKindId::MultimodeFilter => IrNodeKind::MultimodeFilter {
                settings: perty_engine::voice::MultimodeFilterSettings {
                    mode: perty_engine::voice::FilterMode::Lowpass,
                    model: perty_engine::voice::FilterModel::Standard,
                    cutoff: perty_engine::quantities::Hertz::new(2400.0).unwrap(),
                    resonance: perty_engine::quantities::NormalizedValue::new(0.24).unwrap(),
                    velocity_sensitivity: perty_engine::quantities::NormalizedValue::ZERO,
                    key_tracking: perty_engine::quantities::NormalizedValue::ZERO,
                    drive: perty_engine::quantities::Gain::UNITY,
                    envelope_amount: perty_engine::controller::BipolarValue::ZERO,
                    cutoff_mod: perty_engine::controller::BipolarValue::ZERO,
                    morph: perty_engine::quantities::NormalizedValue::ZERO,
                },
            },
            NodeKindId::EnvelopeFollower => IrNodeKind::EnvelopeFollower {
                settings: perty_engine::voice::EnvelopeFollowerSettings {
                    attack: perty_engine::quantities::Milliseconds::new(5.0).unwrap(),
                    release: perty_engine::quantities::Milliseconds::new(50.0).unwrap(),
                    sensitivity: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
                },
            },
            NodeKindId::MidSide => IrNodeKind::MidSide {
                width: perty_engine::quantities::NormalizedValue::FULL,
                mid_gain: perty_engine::quantities::Gain::UNITY,
                side_gain: perty_engine::quantities::Gain::UNITY,
                rotation: perty_engine::controller::BipolarValue::ZERO,
                mix: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::TiltEq => IrNodeKind::TiltEq {
                tilt: perty_engine::controller::BipolarValue::ZERO,
                center: perty_engine::quantities::CutoffFrequency::new(800.0).unwrap(),
                mix: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::HardClamp => IrNodeKind::HardClamp,
            NodeKindId::Distortion => IrNodeKind::Distortion {
                drive: perty_engine::quantities::NormalizedValue::ZERO,
                tone: perty_engine::quantities::NormalizedValue::FULL,
                mix: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::HardClipDistortion => IrNodeKind::HardClipDistortion {
                drive: perty_engine::quantities::NormalizedValue::ZERO,
                tone: perty_engine::quantities::NormalizedValue::FULL,
                mix: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::TubeDistortion => IrNodeKind::TubeDistortion {
                drive: perty_engine::quantities::NormalizedValue::ZERO,
                tone: perty_engine::quantities::NormalizedValue::FULL,
                mix: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::FoldbackDistortion => IrNodeKind::FoldbackDistortion {
                drive: perty_engine::quantities::NormalizedValue::ZERO,
                tone: perty_engine::quantities::NormalizedValue::FULL,
                mix: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::BitcrushDistortion => IrNodeKind::BitcrushDistortion {
                drive: perty_engine::quantities::NormalizedValue::ZERO,
                tone: perty_engine::quantities::NormalizedValue::FULL,
                mix: perty_engine::quantities::NormalizedValue::FULL,
                bit_depth: perty_engine::quantities::BitDepth::DEFAULT,
            },
            NodeKindId::VariableDistortion => IrNodeKind::VariableDistortion {
                drive: perty_engine::quantities::NormalizedValue::ZERO,
                tone: perty_engine::quantities::NormalizedValue::FULL,
                mix: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::Delay => IrNodeKind::Delay {
                sync_division: None,
                mode: perty_engine::inserts::DelayMode::Mono,
                time_left: perty_engine::quantities::DelayTime::MIN,
                time_right: perty_engine::quantities::DelayTime::MIN,
                feedback: perty_engine::quantities::DelayFeedback::ZERO,
                mix: perty_engine::quantities::NormalizedValue::ZERO,
                tone: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::Latency => IrNodeKind::Latency {
                frames: FrameCount::new(7),
            },
            NodeKindId::Sampler => IrNodeKind::Sampler {
                pitch_tracking: perty_engine::sample::PitchTracking::Follow,
                fine_tune: perty_engine::quantities::Cents::ZERO,
                map: perty_engine::sample::SampleMapRef::new(0),
                level: Amplitude::UNITY,
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                start_offset: perty_engine::quantities::NormalizedValue::ZERO,
                play_mode: perty_engine::sample::PlayMode::Sustain,
                direction: perty_engine::sample::PlayDirection::Forward,
            },
            NodeKindId::NoteSampler => IrNodeKind::NoteSampler {
                pitch_tracking: perty_engine::sample::PitchTracking::Follow,
                fine_tune: perty_engine::quantities::Cents::ZERO,
                map: perty_engine::sample::SampleMapRef::new(0),
                level: Amplitude::UNITY,
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                start_offset: perty_engine::quantities::NormalizedValue::ZERO,
                play_mode: perty_engine::sample::PlayMode::Sustain,
                direction: perty_engine::sample::PlayDirection::Forward,
            },
            NodeKindId::FeedbackDelay => IrNodeKind::FeedbackDelay,
            NodeKindId::Compressor => IrNodeKind::Compressor {
                settings: perty_engine::dynamics::CompressorSettings::default(),
            },
            NodeKindId::Monitor => IrNodeKind::Monitor,
            NodeKindId::VoiceAmplifier => IrNodeKind::VoiceAmplifier {
                level: perty_engine::quantities::Amplitude::UNITY,
                pan: perty_engine::controller::BipolarValue::ZERO,
                cv_bipolar: false,
            },
            NodeKindId::VoiceOutput => IrNodeKind::VoiceOutput {
                master: perty_engine::quantities::NormalizedValue::FULL,
                pan: perty_engine::controller::BipolarValue::ZERO,
                muted: false,
                limiting: perty_engine::output::OutputLimiting::SoftKnee,
                dither: false,
            },
            NodeKindId::LaneGate => IrNodeKind::LaneGate {
                lane: perty_engine::articulation::NoteLane::FIRST,
            },
            NodeKindId::StereoVelocityScaler => IrNodeKind::StereoVelocityScaler {
                sensitivity: perty_engine::quantities::NormalizedValue::FULL,
            },
            NodeKindId::StereoMonitor => IrNodeKind::StereoMonitor,
            NodeKindId::StereoToMono => IrNodeKind::StereoToMono,
            NodeKindId::Filter => IrNodeKind::Filter {
                cutoff: CutoffFrequency::new(1_000.0).expect("positive"),
                resonance: Resonance::BUTTERWORTH,
            },
            NodeKindId::Envelope => IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: perty_engine::quantities::NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            NodeKindId::AuxEnvelope => IrNodeKind::AuxEnvelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: perty_engine::quantities::NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            NodeKindId::Lfo => IrNodeKind::Lfo {
                restart_on_assignment: false,
                waveform: perty_engine::ir::LfoWaveform::Sine,
                rate: Hertz::ONE,
                depth: perty_engine::quantities::NormalizedValue::FULL,
                phase_offset: perty_engine::quantities::PhaseOffset::ZERO,
                polarity: perty_engine::ir::LfoPolarity::Bipolar,
                tempo_sync: None,
                seed: None,
            },
        }
    };

    let entries = catalog();
    assert_eq!(
        entries.len(),
        116,
        "every kind but the output node is discoverable"
    );
    for entry in entries {
        // Looked up by the stable identity, never by the display label: a renamed kind is
        // still the same kind, and this is what holds the label apart from the identity.
        let kind = sample(entry.id);
        assert_eq!(kind_id(kind), Some(entry.id), "{}", entry.name);
        let validated: Vec<PortDescription> = ports(kind, ChannelLayout::Mono)
            .iter()
            .map(|port| PortDescription {
                id: port.id(),
                direction: port.direction(),
                domain: port.domain(),
                layout: port.layout(),
                fan_in: port.fan_in(),
            })
            .collect();
        assert_eq!(
            entry.ports, validated,
            "{}: discovery and validation disagree",
            entry.name
        );
        assert!(
            !entry.parameters.is_empty() || !entry.playable,
            "{}",
            entry.name
        );
    }
}

#[test]
fn live_input_is_partition_invariant_and_keeps_one_quantum_of_latency() {
    let ir = common::source_plan(IrNodeKind::AudioInput {
        settings: Gain::new(0.5).unwrap(),
    });
    let plan = admit(&ir, profile(256, ChannelLayout::Mono));
    let input: Vec<f32> = (0_u16..1024).map(|i| f32::from(i + 1) / 1024.0).collect();
    for partition in [1, 37, 64, 127, 256] {
        let (_, mut renderer) = StreamControl::open(
            plan.clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut output = vec![0.0; input.len()];
        for (samples, captured) in output.chunks_mut(partition).zip(input.chunks(partition)) {
            let block = AudioBlockMut::new(samples, captured.len(), ChannelLayout::Mono)
                .unwrap()
                .with_input(captured)
                .unwrap();
            renderer.render(block, TimedEvents::EMPTY).unwrap();
        }
        let latency = perty_engine::time::QUANTUM_FRAMES as usize;
        assert!(output[..latency].iter().all(|sample| *sample == 0.0));
        for (&actual, &captured) in output[latency..].iter().zip(&input) {
            assert_eq!(actual, captured * 0.5);
        }
    }
    let mut samples = [0.0; 2];
    let mut block = AudioBlockMut::new(&mut samples, 1, ChannelLayout::Stereo).unwrap();
    assert!(block.reborrow().with_input(&[0.5]).is_err());
    assert!(block.with_input(&[f32::NAN, 1.0]).is_err());
}

#[test]
fn mixer_soft_limits_after_signed_channel_and_master_gains() {
    let mixer = NodeId::new(77);
    for limiter_enabled in [false, true] {
        let graph = GraphIr::builder()
            .node(
                SOURCE,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(
                mixer,
                IrNodeKind::Mixer {
                    settings: perty_engine::voice::MixerSettings {
                        input_levels: [Gain::new(-0.25).unwrap(); 8],
                        master: Gain::new(2.0).unwrap(),
                        mute: false,
                        limiter_enabled,
                    },
                },
                ExecutionScope::Global,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (mixer, PortId::new(7)),
                SignalDomain::Audio,
            )
            .connect(
                (mixer, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap();
        let audio = render(&admit(&graph, profile(128, ChannelLayout::Mono)), 128);
        let expected = if limiter_enabled {
            (-0.5_f64).tanh() as f32
        } else {
            -0.5
        };
        assert!(
            audio[64..]
                .iter()
                .all(|sample| (*sample - expected).abs() < f32::EPSILON)
        );
    }
}

#[test]
fn voice_amplifier_stereo_inlets_preserve_channels_with_unpatched_mono_in() {
    use perty_engine::{
        controller::BipolarValue,
        node::{AMPLIFIER_CONTROL, AMPLIFIER_IN_L, AMPLIFIER_IN_R},
        quantities::NormalizedValue,
    };

    let left_src = NodeId::new(10);
    let right_src = NodeId::new(11);
    let cv_src = NodeId::new(12);
    let amp = NodeId::new(13);
    let out_node = NodeId::new(14);
    // `in` (port 0) is intentionally unpatched so the arena aliases `cv` (first patched input)
    // in-place with `amp`'s mono output buffer, exercising `InputBuffer::InPlace` on `cv_in`!
    let graph = GraphIr::builder()
        .node(
            left_src,
            IrNodeKind::Constant {
                level: Amplitude::new(0.8).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            right_src,
            IrNodeKind::Constant {
                level: Amplitude::new(0.2).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            cv_src,
            IrNodeKind::ControlConstant {
                value: NormalizedValue::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            amp,
            IrNodeKind::VoiceAmplifier {
                level: Amplitude::UNITY,
                pan: BipolarValue::ZERO,
                cv_bipolar: false,
            },
            ExecutionScope::Global,
        )
        .node(
            out_node,
            IrNodeKind::VoiceOutput {
                master: NormalizedValue::FULL,
                pan: BipolarValue::ZERO,
                muted: false,
                limiting: perty_engine::output::OutputLimiting::Unbounded,
                dither: false,
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (left_src, PortId::FIRST),
            (amp, AMPLIFIER_IN_L),
            SignalDomain::Audio,
        )
        .connect(
            (right_src, PortId::FIRST),
            (amp, AMPLIFIER_IN_R),
            SignalDomain::Audio,
        )
        .connect(
            (cv_src, PortId::FIRST),
            (amp, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (amp, PortId::new(1)),
            (out_node, PortId::new(1)),
            SignalDomain::Audio,
        )
        .connect(
            (amp, PortId::new(2)),
            (out_node, PortId::new(2)),
            SignalDomain::Audio,
        )
        .connect(
            (out_node, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();

    let plan = admit(&graph, profile(128, ChannelLayout::Stereo));
    let (_control, mut renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("an admitted stereo plan prepares");
    let mut stereo = vec![0.0_f32; 128 * 2];
    let block =
        AudioBlockMut::new(&mut stereo, 128, ChannelLayout::Stereo).expect("a stereo block");
    renderer
        .render(block, TimedEvents::EMPTY)
        .expect("a stereo block renders");
    let last_l = stereo[stereo.len() - 2];
    let last_r = stereo[stereo.len() - 1];
    // At center pan (`pan = 0.0`), both channels scale by the same constant-power pan gain;
    // with `left_src = 0.8`, `right_src = 0.2`, `cv = 0.5`, left must be 4x right and non-zero!
    assert!(
        last_l > 0.1 && last_r > 0.02,
        "stereo VoiceAmplifier with in-place CV must stay audible: L={last_l} R={last_r}"
    );
    assert!(
        ((last_l / last_r) - 4.0).abs() < 1e-4,
        "stereo separation must be preserved 4:1: L={last_l} R={last_r}"
    );
}

#[test]
fn control_mixer_sums_control_channels_and_applies_optional_limiter() {
    use perty_engine::{
        node::AMPLIFIER_CONTROL,
        quantities::{Gain, NormalizedValue},
    };

    for limiter_enabled in [false, true] {
        let cv_a = NodeId::new(20);
        let cv_b = NodeId::new(21);
        let cmix = NodeId::new(22);
        let amp = NodeId::new(23);
        let graph = GraphIr::builder()
            .node(
                SOURCE,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(
                cv_a,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(0.6).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                cv_b,
                IrNodeKind::ControlConstant {
                    value: NormalizedValue::new(0.4).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                cmix,
                IrNodeKind::ControlMixer {
                    settings: perty_engine::voice::MixerSettings {
                        input_levels: [
                            Gain::new(0.5).unwrap(),
                            Gain::new(0.5).unwrap(),
                            Gain::new(0.0).unwrap(),
                            Gain::new(0.0).unwrap(),
                            Gain::new(0.0).unwrap(),
                            Gain::new(0.0).unwrap(),
                            Gain::new(0.0).unwrap(),
                            Gain::new(0.0).unwrap(),
                        ],
                        master: Gain::new(1.5).unwrap(),
                        mute: false,
                        limiter_enabled,
                    },
                },
                ExecutionScope::Global,
            )
            .node(amp, IrNodeKind::Amplifier, ExecutionScope::Global)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (cv_a, PortId::FIRST),
                (cmix, PortId::new(0)),
                SignalDomain::Control,
            )
            .connect(
                (cv_b, PortId::FIRST),
                (cmix, PortId::new(1)),
                SignalDomain::Control,
            )
            .connect(
                (SOURCE, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (cmix, PortId::FIRST),
                (amp, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (amp, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap();

        let audio = render(&admit(&graph, profile(128, ChannelLayout::Mono)), 128);
        // (0.6 * 0.5 + 0.4 * 0.5) * 1.5 = 0.75
        let expected = if limiter_enabled {
            (0.75_f64).tanh() as f32
        } else {
            0.75
        };
        assert!(
            audio[64..]
                .iter()
                .all(|sample| (*sample - expected).abs() < 1e-5),
            "ControlMixer limiter={limiter_enabled}: expected {expected}, got {}",
            audio[64]
        );
    }
}
