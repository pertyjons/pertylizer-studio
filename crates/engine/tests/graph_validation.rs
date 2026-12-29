//! P02-T002: one refusal case per validation rule, each asserting the fields its own
//! failure class requires.
//!
//! The Phase 2 exit gate asks for "a useful path-local diagnostic for an invalid cable
//! and for a missing output path". Useful is the load-bearing word: a cable error has
//! to name the edge, both endpoints, and both mismatched values, while a fan-in
//! violation names the competing edges and a cycle names the edge that closes it.
//! Those are different fields, so a single shape imposed on all of them would leave
//! some cases naming things a reader cannot act on.

mod common;

use common::{OUTPUT, SOURCE, profile};
use perty_engine::compile::{RenderConfig, compile};
use perty_engine::diagnostics::{CompileError, CompileWarning};
use perty_engine::ir::{
    ChannelTag, EdgeId, ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain,
};
use perty_engine::offline::render_offline;
use perty_engine::quantities::{
    Amplitude, ChannelLayout, CutoffFrequency, Gain, NormalizedValue, Resonance, Seconds,
};
use perty_engine::time::{FrameCount, PlanPosition};
use perty_engine::validate::PortDirection;

const GAIN: NodeId = NodeId::new(3);
const SECOND_GAIN: NodeId = NodeId::new(4);

fn level(value: f32) -> Amplitude {
    Amplitude::new(value).expect("a finite test amplitude")
}

fn factor(value: f32) -> Gain {
    Gain::new(value).expect("a finite test gain factor")
}

fn constant(value: f32) -> IrNodeKind {
    IrNodeKind::Constant {
        level: level(value),
    }
}

/// Compile against a mono harness profile, expecting a refusal.
fn refuse(ir: &GraphIr) -> CompileError {
    compile(ir, &RenderConfig::new(profile(256, ChannelLayout::Mono)))
        .into_plan()
        .expect_err("the plan must be refused")
}

#[test]
fn a_port_the_node_does_not_declare_is_refused_and_named() {
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::new(7)),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::UnknownPort {
            edge,
            node,
            port,
            needed,
        } => {
            assert_eq!(edge, EdgeId::FIRST);
            assert_eq!(node, OUTPUT);
            assert_eq!(port, PortId::new(7));
            assert_eq!(needed, PortDirection::Input);
        }
        other => panic!("expected an unknown-port refusal, got {other:?}"),
    }
}

#[test]
fn a_cable_into_an_output_port_is_a_direction_mistake_and_says_so() {
    // The port exists; the cable is backwards. Saying "node 2 has no port 0" here would
    // send a reader looking for a missing port that is right there.
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(SECOND_GAIN, constant(0.25), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (SECOND_GAIN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::PortDirection {
            edge,
            node,
            port,
            needed,
            other_node,
            other_port,
        } => {
            assert_eq!(edge, EdgeId::FIRST);
            assert_eq!(node, SECOND_GAIN);
            assert_eq!(port, PortId::FIRST);
            assert_eq!(needed, PortDirection::Input);
            assert_eq!(other_node, SOURCE, "a diagnostic names the whole cable");
            assert_eq!(other_port, PortId::FIRST);
        }
        other => panic!("expected a direction refusal, got {other:?}"),
    }
}

#[test]
fn an_edge_that_declares_another_domain_is_refused_naming_all_three() {
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Control,
        )
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::DomainMismatch {
            edge,
            source_node,
            source_domain,
            target_node,
            target_domain,
            declared,
            ..
        } => {
            assert_eq!(edge, EdgeId::FIRST);
            assert_eq!(source_node, SOURCE);
            assert_eq!(target_node, OUTPUT);
            assert_eq!(source_domain, SignalDomain::Audio);
            assert_eq!(target_domain, SignalDomain::Audio);
            assert_eq!(
                declared,
                SignalDomain::Control,
                "the refusal must say what the edge claimed, not only what the ports are"
            );
        }
        other => panic!("expected a domain refusal, got {other:?}"),
    }
}

#[test]
fn several_edges_into_one_input_are_refused_and_the_competing_ones_are_named() {
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(SECOND_GAIN, constant(0.25), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND_GAIN, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::UnsupportedFanIn {
            node,
            port,
            edges,
            first,
            second,
        } => {
            assert_eq!(node, OUTPUT);
            assert_eq!(port, PortId::FIRST);
            assert_eq!(edges, 2);
            assert_eq!(first, EdgeId::FIRST);
            assert_eq!(
                second,
                EdgeId::new(1),
                "a count alone does not say which cables to look at"
            );
        }
        other => panic!("expected a fan-in refusal, got {other:?}"),
    }
}

#[test]
fn one_over_subscribed_input_produces_one_diagnostic() {
    // Three edges into one port is one mistake, not three.
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(SECOND_GAIN, constant(0.25), ExecutionScope::Global)
        .node(GAIN, constant(0.125), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND_GAIN, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (GAIN, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::UnsupportedFanIn { edges, .. } => assert_eq!(edges, 3),
        other => panic!("expected a fan-in refusal, got {other:?}"),
    }
}

#[test]
fn a_cycle_is_refused_and_the_closing_edge_is_named() {
    // Two gains feeding each other. ADR-0033 owns the delay-boundary rule that would
    // let a cycle be scheduled; it is `Proposed`, so every cycle is refused and the
    // diagnostic promises nothing about breaking it.
    let ir = GraphIr::builder()
        .node(
            GAIN,
            IrNodeKind::Gain {
                factor: factor(0.5),
            },
            ExecutionScope::Global,
        )
        .node(
            SECOND_GAIN,
            IrNodeKind::Gain {
                factor: factor(0.5),
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (GAIN, PortId::FIRST),
            (SECOND_GAIN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND_GAIN, PortId::FIRST),
            (GAIN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::Cycle { edge, node, nodes } => {
            assert_eq!(
                edge,
                EdgeId::new(1),
                "the closing edge is the one to remove"
            );
            assert_eq!(node, GAIN);
            assert!(
                nodes.get() >= 2,
                "a two-node cycle walks at least two nodes"
            );
        }
        other => panic!("expected a cycle refusal, got {other:?}"),
    }
}

#[test]
fn a_node_feeding_itself_is_a_cycle_too() {
    let ir = GraphIr::builder()
        .node(
            GAIN,
            IrNodeKind::Gain {
                factor: factor(0.5),
            },
            ExecutionScope::Global,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (GAIN, PortId::FIRST),
            (GAIN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::Cycle { node, .. } => assert_eq!(node, GAIN),
        other => panic!("expected a cycle refusal, got {other:?}"),
    }
}

#[test]
fn sources_with_no_output_node_are_refused_and_counted() {
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(SECOND_GAIN, constant(0.25), ExecutionScope::Global)
        .build()
        .expect("readable plan");

    match refuse(&ir) {
        CompileError::MissingOutput { sources } => assert_eq!(sources.get(), 2),
        other => panic!("expected a missing-output refusal, got {other:?}"),
    }
}

#[test]
fn an_output_nothing_reaches_warns_rather_than_refusing() {
    // Refusing would mean the engine rejects a plan the moment a cable is unplugged,
    // which is a legitimate intermediate state. Saying nothing would leave a silent
    // render unexplained. So: a warning, and the plan still compiles.
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .expect("readable plan");

    let outcome = compile(&ir, &RenderConfig::new(profile(256, ChannelLayout::Mono)));
    assert!(
        outcome.plan().is_ok(),
        "an unreached output is a warning, not a refusal"
    );
    let warning = outcome
        .warnings()
        .iter()
        .copied()
        .find(|warning| matches!(warning, CompileWarning::OutputNotReached { .. }))
        .expect("an unreached output must be reported");
    match warning {
        CompileWarning::OutputNotReached { output } => assert_eq!(output, OUTPUT),
        other => panic!("expected the unreached-output warning, got {other:?}"),
    }
    assert!(warning.to_string().contains("renders silence"));
}

#[test]
fn the_empty_plan_stays_legal_and_says_nothing() {
    // The Phase 1 exit gate requires an empty plan to render, so "sources without an
    // output" must not catch a plan that has neither.
    let outcome = compile(
        &GraphIr::empty(),
        &RenderConfig::new(profile(256, ChannelLayout::Mono)),
    );
    assert!(outcome.plan().is_ok());
    assert!(
        outcome.warnings().is_empty(),
        "an empty plan is not an unfinished one"
    );
}

#[test]
fn a_mono_source_into_a_stereo_output_is_converted_rather_than_refused() {
    // ADR-0002 clause 6: mono into stereo is the one implicit conversion this phase
    // inserts, and both channels must carry it.
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.25), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    let plan = compile(&ir, &RenderConfig::new(profile(256, ChannelLayout::Stereo)))
        .into_plan()
        .expect("a mono source into a stereo stream is legal");
    let rendered = render_offline(plan, FrameCount::new(64), PlanPosition::ZERO, &[])
        .expect("the plan renders");

    assert_eq!(rendered.len(), 128, "64 stereo frames are 128 samples");
    for frame in rendered.as_chunks::<2>().0 {
        assert!((frame[0] - 0.25).abs() < f32::EPSILON);
        assert!(
            (frame[1] - frame[0]).abs() < f32::EPSILON,
            "the duplication must reach both channels"
        );
    }
}

/// Every node kind there is, and its pattern, from **one** definition.
///
/// A premise stated over "the catalog" is worth nothing if the catalog is a hand-written
/// list: an earlier form of this held six of the nine kinds and would have kept passing
/// while `Filter`, `Envelope` or `Amplifier` declared whatever they liked. Pairing the
/// value with its pattern here is what closes that. Adding a variant makes `is_covered`'s
/// match non-exhaustive, and the only way to make it compile again is another
/// `value => pattern` pair — which *is* the catalog entry, so the routine fix cannot
/// restore compilation while leaving the new kind untested.
macro_rules! catalog {
    ($($value:expr => $pattern:pat),+ $(,)?) => {
        /// Every `IrNodeKind`, with a representative value for each.
        fn catalog() -> Vec<IrNodeKind> {
            vec![$($value),+]
        }

        /// Exhaustive by construction: one arm per pair above.
        #[expect(dead_code, reason = "its exhaustiveness is the check, not its callers")]
        fn is_covered(kind: IrNodeKind) -> bool {
            match kind {
                $($pattern => true),+
            }
        }
    };
}

fn script_kind(domain: perty_engine::script::ScriptDomain) -> IrNodeKind {
    use perty_engine::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    let mut identity =
        ScriptIdentity::new(NodeId::new(999), ScriptStateId::new(1), ProjectSeed::new(1));
    let program = if domain == perty_engine::script::ScriptDomain::Note {
        identity.compile_note("out.pitch = note_pitch", common::rate(48_000.0), &[])
    } else if matches!(domain, perty_engine::script::ScriptDomain::Audio(_)) {
        identity.compile_audio("out = 0", common::rate(48_000.0), ChannelLayout::Mono, &[])
    } else {
        identity.compile_control("out = 0", common::rate(48_000.0), &[])
    }
    .expect("program");
    GraphIr::builder()
        .script(program, ExecutionScope::Global)
        .build()
        .expect("IR")
        .nodes()[0]
        .kind()
}

catalog! {
    script_kind(perty_engine::script::ScriptDomain::Note) => IrNodeKind::NoteScript { .. },
    script_kind(perty_engine::script::ScriptDomain::Control) => IrNodeKind::Script { .. },
    script_kind(perty_engine::script::ScriptDomain::Audio(ChannelLayout::Mono)) => IrNodeKind::AudioScript { .. },
    IrNodeKind::Controller { kind: perty_engine::controller::ControllerKind::ModWheel } => IrNodeKind::Controller { .. },
    IrNodeKind::NoteSource { kind: perty_engine::controller::NoteSource::Pressure } => IrNodeKind::NoteSource { .. },
    IrNodeKind::Silence => IrNodeKind::Silence,
    constant(0.5) => IrNodeKind::Constant { .. },
    IrNodeKind::ControlConstant {
        value: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::ControlConstant { .. },
    IrNodeKind::TransportClock {
        source: perty_engine::ir::TransportClockSource::BeatPhase,
        tempo: perty_engine::tempo::Bpm::DEFAULT,
        bar_beats: perty_engine::ir::BarBeats::FOUR_FOUR,
    } => IrNodeKind::TransportClock { .. },
    IrNodeKind::Sine {
        frequency: perty_engine::quantities::Hertz::new(440.0).expect("finite"),
        amplitude: level(0.5),
    } => IrNodeKind::Sine { .. },
    IrNodeKind::Saw {
        frequency: perty_engine::quantities::Hertz::new(440.0).expect("finite"),
        amplitude: level(0.5),
    } => IrNodeKind::Saw { .. },
    IrNodeKind::Impulse { position: PlanPosition::ZERO } => IrNodeKind::Impulse { .. },
    IrNodeKind::Gain { factor: factor(0.5) } => IrNodeKind::Gain { .. },
    IrNodeKind::VelocityScaler {
        sensitivity: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::VelocityScaler { .. },
    IrNodeKind::Channel {
        fader: level(1.0),
        pan: perty_engine::controller::BipolarValue::ZERO,
        muted: false,
    } => IrNodeKind::Channel { .. },
    IrNodeKind::Mix => IrNodeKind::Mix,
    IrNodeKind::MonoSum => IrNodeKind::MonoSum,
    IrNodeKind::ControlSum => IrNodeKind::ControlSum,
    IrNodeKind::LaneGate {
        lane: perty_engine::articulation::NoteLane::FIRST,
    } => IrNodeKind::LaneGate { .. },
    IrNodeKind::Balance {
        level: level(1.0),
        pan: perty_engine::controller::BipolarValue::ZERO,
        muted: false,
    } => IrNodeKind::Balance { .. },
    IrNodeKind::Trim { level: level(1.0) } => IrNodeKind::Trim { .. },
    IrNodeKind::MasterGain { level: level(1.0) } => IrNodeKind::MasterGain { .. },
    IrNodeKind::Send { level: level(1.0), muted: false } => IrNodeKind::Send { .. },
    IrNodeKind::PostFaderSend {
        fader: level(1.0),
        pan: perty_engine::controller::BipolarValue::ZERO,
        muted: false,
        level: level(1.0),
    } => IrNodeKind::PostFaderSend { .. },
    IrNodeKind::SoftClip => IrNodeKind::SoftClip,
    IrNodeKind::Waveshaper {settings:perty_engine::inserts::WaveshaperSettings {curve:perty_engine::inserts::WaveshaperCurve::SineFold, drive:perty_engine::quantities::NormalizedValue::new(0.65).unwrap(), bias:perty_engine::controller::BipolarValue::new(-0.1).unwrap(), symmetry:perty_engine::controller::BipolarValue::new(0.3).unwrap(), mix:perty_engine::quantities::NormalizedValue::new(0.7).unwrap()}} => IrNodeKind::Waveshaper { .. },
    IrNodeKind::Phaser {settings:perty_engine::inserts::PhaserSettings {rate:perty_engine::quantities::Hertz::new(0.45).unwrap(), depth:perty_engine::quantities::NormalizedValue::new(0.8).unwrap(), feedback:perty_engine::controller::BipolarValue::new(-0.4).unwrap(), center_freq:perty_engine::quantities::Hertz::new(1234.5).unwrap(), mix:perty_engine::quantities::NormalizedValue::new(0.65).unwrap()}} => IrNodeKind::Phaser { .. },
    IrNodeKind::Univibe {settings:perty_engine::inserts::UnivibeSettings {rate:perty_engine::quantities::Hertz::new(1.2).unwrap(), depth:perty_engine::quantities::NormalizedValue::new(0.85).unwrap(), feedback:perty_engine::quantities::NormalizedValue::new(0.6).unwrap(), mix:perty_engine::quantities::NormalizedValue::new(0.75).unwrap()}} => IrNodeKind::Univibe { .. },
    IrNodeKind::Flanger {settings:perty_engine::inserts::FlangerSettings {rate:perty_engine::quantities::Hertz::new(1.1).unwrap(), depth:perty_engine::quantities::NormalizedValue::new(0.8).unwrap(), feedback:perty_engine::controller::BipolarValue::new(-0.55).unwrap(), delay:perty_engine::quantities::Milliseconds::new(2.3).unwrap(), mix:perty_engine::quantities::NormalizedValue::new(0.7).unwrap()}} => IrNodeKind::Flanger { .. },
    IrNodeKind::EnsembleChorus {settings:perty_engine::inserts::EnsembleChorusSettings {rate:perty_engine::quantities::Hertz::new(0.65).unwrap(), depth:perty_engine::quantities::Milliseconds::new(1.7).unwrap(), base_delay:perty_engine::quantities::Milliseconds::new(15.0).unwrap(), mix:perty_engine::quantities::NormalizedValue::new(0.7).unwrap(), tone:perty_engine::quantities::NormalizedValue::new(0.67).unwrap(), noise:perty_engine::quantities::NormalizedValue::new(0.2).unwrap(), stereo_width:perty_engine::quantities::NormalizedValue::new(0.75).unwrap(), voices:perty_engine::inserts::NodeVoiceCount::DUAL}} => IrNodeKind::EnsembleChorus { .. },
    IrNodeKind::TransientShaper {
        settings: perty_engine::inserts::TransientShaperSettings {
            attack: perty_engine::quantities::Decibels::new(0.0).unwrap(),
            sustain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
            sensitivity: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
            window: perty_engine::quantities::Milliseconds::new(10.0).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
        },
    } => IrNodeKind::TransientShaper { .. },
    IrNodeKind::CrossoverSplitter {
        settings: perty_engine::inserts::CrossoverSplitterSettings {
            frequency: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
            low_gain: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
            high_gain: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
        },
    } => IrNodeKind::CrossoverSplitter { .. },
    IrNodeKind::FrequencyShifter {
        settings: perty_engine::inserts::FrequencyShifterSettings {
            shift: perty_engine::quantities::Hertz::new(0.0).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
            mode: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
        },
    } => IrNodeKind::FrequencyShifter { .. },
    IrNodeKind::ModalResonator {
        settings: perty_engine::inserts::ModalResonatorSettings {
            base_note: perty_engine::quantities::MidiNote::new(60).unwrap(),
            spread: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
            modes: perty_engine::inserts::NodeVoiceCount::new(8),
            decay: perty_engine::quantities::NormalizedValue::new(0.6).unwrap(),
            brightness: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
        },
    } => IrNodeKind::ModalResonator { .. },
    IrNodeKind::BbdDelay {
        settings: perty_engine::inserts::BbdDelaySettings {
            time: perty_engine::quantities::Seconds::new(0.3).unwrap(),
            feedback: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            tone: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            wow_flutter: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
            clock_noise: perty_engine::quantities::NormalizedValue::new(0.2).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
        },
    } => IrNodeKind::BbdDelay { .. },
IrNodeKind::Reverb { settings: perty_engine::inserts::ReverbSettings {
room_size: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
pre_delay: perty_engine::quantities::Seconds::new(0.0).unwrap(),
damping: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
width: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
mix: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
decay: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
diffusion: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
low_cut: perty_engine::quantities::Hertz::new(80.0).unwrap(),
}} => IrNodeKind::Reverb { .. },
IrNodeKind::Chorus { settings: perty_engine::inserts::ChorusSettings {
rate: perty_engine::quantities::Hertz::new(0.5).unwrap(),
depth: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
mix: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
voices: perty_engine::inserts::NodeVoiceCount::new(2),
}} => IrNodeKind::Chorus { .. },
IrNodeKind::Eq { settings: perty_engine::inserts::EqSettings {
low_frequency: perty_engine::quantities::Hertz::new(200.0).unwrap(),
low_gain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
mid_frequency: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
mid_gain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
mid_q: perty_engine::quantities::Resonance::new(1.0).unwrap(),
high_frequency: perty_engine::quantities::Hertz::new(4000.0).unwrap(),
high_gain: perty_engine::quantities::Decibels::new(0.0).unwrap(),
mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
}} => IrNodeKind::Eq { .. },
IrNodeKind::Limiter { settings: perty_engine::inserts::LimiterSettings {
ceiling: perty_engine::quantities::Decibels::new(-0.3).unwrap(),
look_ahead: perty_engine::quantities::Milliseconds::new(3.0).unwrap(),
release: perty_engine::quantities::Milliseconds::new(100.0).unwrap(),
mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
}} => IrNodeKind::Limiter { .. },
    IrNodeKind::ReverseGateReverb {
        settings: perty_engine::inserts::ReverseGateReverbSettings {
            window: perty_engine::quantities::Milliseconds::new(600.0).unwrap(),
            mode: perty_engine::inserts::ReverseGateMode::Reverse,
            trigger: perty_engine::inserts::ReverseGateTrigger::Periodic,
            threshold: perty_engine::quantities::Decibels::new(-24.0).unwrap(),
            gate_time: perty_engine::quantities::Milliseconds::new(120.0).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
        },
    } => IrNodeKind::ReverseGateReverb { .. },
    IrNodeKind::GranularFx {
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
    } => IrNodeKind::GranularFx { .. },
    IrNodeKind::ShimmerReverb {
        settings: perty_engine::inserts::ShimmerReverbSettings {
            room_size: perty_engine::quantities::NormalizedValue::new(0.6).unwrap(),
            decay: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
            damping: perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),
            pre_delay: perty_engine::quantities::Seconds::new(0.0).unwrap(),
            pitch: perty_engine::quantities::Semitones::new(12.0).unwrap(),
            shimmer: perty_engine::quantities::NormalizedValue::new(0.35).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),
        },
    } => IrNodeKind::ShimmerReverb { .. },
    IrNodeKind::Convolver{settings:perty_engine::inserts::ConvolverSettings{ir_type:perty_engine::inserts::ImpulseResponse::Plate,mix:perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),pre_delay:perty_engine::quantities::Milliseconds::new(0.0).unwrap(),decay:perty_engine::inserts::ConvolverDecay::FULL,brightness:perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),dynamic:perty_engine::quantities::NormalizedValue::new(0.0).unwrap()}} => IrNodeKind::Convolver{..},
    IrNodeKind::PhaseVocoder{settings:perty_engine::inserts::PhaseVocoderSettings{fft_size:perty_engine::inserts::FftSizeOption::Fft1024,mix:perty_engine::quantities::NormalizedValue::MAX,freeze:false,pitch_shift:perty_engine::quantities::Semitones::new(0.0).unwrap()}} => IrNodeKind::PhaseVocoder{..},
    IrNodeKind::SpectralBlur{settings:perty_engine::inserts::SpectralBlurSettings{fft_size:perty_engine::inserts::FftSizeOption::Fft1024,mix:perty_engine::quantities::NormalizedValue::MAX,freeze:false,blur_time:perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),blur_freq:perty_engine::quantities::NormalizedValue::new(0.3).unwrap()}} => IrNodeKind::SpectralBlur{..},
    IrNodeKind::Vocoder {
        settings: perty_engine::inserts::VocoderSettings {
            order: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            window_size: perty_engine::quantities::Milliseconds::new(20.0).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
        },
    } => IrNodeKind::Vocoder { .. },
    IrNodeKind::BodyResonance {
        settings: perty_engine::voice::BodyResonanceSettings {
            freq: perty_engine::quantities::Hertz::new(200.0).unwrap(),
            resonance: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            size: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            bright: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),
        },
    } => IrNodeKind::BodyResonance { .. },
    IrNodeKind::VectorMixer{x:perty_engine::controller::BipolarValue::CENTER,y:perty_engine::controller::BipolarValue::CENTER} => IrNodeKind::VectorMixer { .. },
    IrNodeKind::LadderFilter {
        settings: perty_engine::voice::LadderFilterSettings {
            cutoff: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
            resonance: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
            drive: perty_engine::quantities::Gain::new(1.0).unwrap(),
        },
    } => IrNodeKind::LadderFilter { .. },
    IrNodeKind::FormantFilter {
        settings: perty_engine::voice::FormantFilterSettings {
            vowel: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
            cutoff: perty_engine::quantities::Hertz::new(1000.0).unwrap(),
            resonance: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            mix: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
        },
    } => IrNodeKind::FormantFilter { .. },
    IrNodeKind::DriftGenerator {
        settings: perty_engine::voice::DriftGeneratorSettings {
            seed: perty_engine::voice::VoiceNoiseSeed::from_identity(1),
            rate: perty_engine::quantities::Hertz::new(0.2).unwrap(),
            depth: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            smoothness: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
        },
    } => IrNodeKind::DriftGenerator { .. },
    IrNodeKind::SubOscillator {
        settings: perty_engine::voice::SubOscillatorSettings {
            waveform: perty_engine::voice::SubOscWaveform::Square,
            octave: perty_engine::voice::SubOscOctave::MinusOne,
            level: perty_engine::quantities::Gain::new(0.5).unwrap(),
            glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
        },
    } => IrNodeKind::SubOscillator { .. },
    IrNodeKind::AdditiveOsc {
        settings: perty_engine::voice::AdditiveOscSettings {
            tilt: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            odd_even: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            brightness: perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),
            stretch: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
            randomize: perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),
            level: perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),
            glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap(),
        },
    } => IrNodeKind::AdditiveOsc { .. },
    IrNodeKind::AmFormant {
        settings: perty_engine::voice::AmFormantSettings {
            vowel: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
            carrier_ratio: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            depth: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
            level: perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),
        },
    } => IrNodeKind::AmFormant { .. },
    IrNodeKind::RingMod {
        settings: perty_engine::voice::RingModSettings {
            carrier_freq: perty_engine::quantities::Hertz::new(440.0).unwrap(),
            carrier_wave: perty_engine::voice::Waveform::Sine,
            mix: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            freq_ratio: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            key_track: perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),
        },
    } => IrNodeKind::RingMod { .. },
    IrNodeKind::Noise { settings: perty_engine::voice::NoiseSettings { color: perty_engine::voice::NoiseColor::Pink, seed: perty_engine::voice::VoiceNoiseSeed::new(1), level: perty_engine::quantities::Gain::new(1.0).unwrap() } } => IrNodeKind::Noise { .. },
    IrNodeKind::Mixer { settings: perty_engine::voice::MixerSettings { input_levels: [perty_engine::quantities::Gain::new(1.0).unwrap(); 8], master: perty_engine::quantities::Gain::new(1.0).unwrap(), mute: false, limiter_enabled: false } } => IrNodeKind::Mixer { .. },
    IrNodeKind::ControlMixer { settings: perty_engine::voice::MixerSettings { input_levels: [perty_engine::quantities::Gain::new(1.0).unwrap(); 8], master: perty_engine::quantities::Gain::new(1.0).unwrap(), mute: false, limiter_enabled: false } } => IrNodeKind::ControlMixer { .. },
    IrNodeKind::AudioInput { settings: perty_engine::quantities::Gain::new(1.0).unwrap() } => IrNodeKind::AudioInput { .. },
    IrNodeKind::Wavetable { settings: perty_engine::voice::WavetableSettings { bank: perty_engine::voice::WaveBank::Basic, position: perty_engine::quantities::NormalizedValue::ZERO, detune: perty_engine::quantities::PitchCents::new(0.0).unwrap(), octave: perty_engine::quantities::Semitones::new(0.0).unwrap(), level: perty_engine::quantities::Gain::new(1.0).unwrap(), glide_time: perty_engine::quantities::Seconds::new(0.0).unwrap() } } => IrNodeKind::Wavetable { .. },
    IrNodeKind::Mseg { settings: perty_engine::voice::MsegSettings { segments: [perty_engine::voice::MsegSegment { time: perty_engine::quantities::Seconds::new(0.01).unwrap(),target: perty_engine::quantities::NormalizedValue::MAX, curve: perty_engine::controller::BipolarValue::ZERO };16], active:perty_engine::voice::StepCount::new(4), sustain:perty_engine::voice::MsegSlot::new(2).unwrap(), loop_start:perty_engine::voice::MsegSlot::new(0).unwrap(),loop_end:perty_engine::voice::MsegSlot::new(1).unwrap(), loop_enabled:false,scale:perty_engine::voice::EnvelopeTimeScale::UNITY } } => IrNodeKind::Mseg { .. },
    IrNodeKind::MechanicalNoise {
        settings: perty_engine::voice::MechanicalNoiseSettings {
            seed: perty_engine::voice::VoiceNoiseSeed::from_identity(1),
            noise_type: perty_engine::voice::MechanicalNoiseType::KeyDown,
            duration: perty_engine::quantities::Milliseconds::new(10.0).unwrap(),
            cutoff: perty_engine::quantities::Hertz::new(3000.0).unwrap(),
            vel_sens: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
            level: perty_engine::quantities::Gain::new(0.1).unwrap(),
        },
    } => IrNodeKind::MechanicalNoise { .. },
    IrNodeKind::KineticModulator{settings:perty_engine::voice::KineticModulatorSettings{duration:perty_engine::quantities::Seconds::new(0.5).unwrap(),curve:perty_engine::voice::EasingCurve::CubicOut,overshoot:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),loop_mode:perty_engine::voice::KineticLoopMode::OneShot,bipolar:false,retrigger:true}} => IrNodeKind::KineticModulator{..},
    IrNodeKind::Fooglers{settings:perty_engine::voice::FooglersSettings{tap1:perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),tap2:perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),feedback:perty_engine::quantities::NormalizedValue::new(0.8).unwrap(),damping:perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),level:perty_engine::quantities::NormalizedValue::new(0.5).unwrap()}} => IrNodeKind::Fooglers{..},
    IrNodeKind::LaSynth{settings:perty_engine::voice::LaSynthSettings{attack_type:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),attack_time:perty_engine::quantities::Milliseconds::new(30.0).unwrap(),attack_level:perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),x_fade_time:perty_engine::quantities::Milliseconds::new(50.0).unwrap(),brightness:perty_engine::quantities::NormalizedValue::new(0.5).unwrap()}} => IrNodeKind::LaSynth{..},
    IrNodeKind::PadSynth{settings:perty_engine::voice::PadSynthSettings{bandwidth:perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),tilt:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),detune:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),base_freq:perty_engine::quantities::Hertz::new(261.63).unwrap(),level:perty_engine::quantities::NormalizedValue::new(0.8).unwrap()}} => IrNodeKind::PadSynth{..},
    IrNodeKind::ChaoticOsc{settings:perty_engine::voice::ChaoticOscSettings{system:perty_engine::voice::ChaoticSystem::Rossler,rate:perty_engine::quantities::Hertz::new(1.0).unwrap(),chaos:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),depth:perty_engine::quantities::NormalizedValue::new(1.0).unwrap()}} => IrNodeKind::ChaoticOsc{..},
    IrNodeKind::MathOscillator{settings:perty_engine::voice::MathOscillatorSettings{algorithm:perty_engine::voice::MathAlgo::SineFM,frequency:perty_engine::quantities::Hertz::new(440.0).unwrap(),param_a:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),param_b:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),param_c:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),level:perty_engine::quantities::Gain::new(1.0).unwrap(),glide_time:perty_engine::quantities::Seconds::new(0.0).unwrap()}} => IrNodeKind::MathOscillator{..},
    IrNodeKind::BeatDetector{settings:perty_engine::voice::BeatDetectorSettings{sensitivity:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),filter_freq:perty_engine::quantities::Hertz::new(150.0).unwrap(),hold_time:perty_engine::quantities::Milliseconds::new(50.0).unwrap()}} => IrNodeKind::BeatDetector{..},
    IrNodeKind::PitchTracker{settings:perty_engine::voice::PitchTrackerSettings{sensitivity:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),min_freq:perty_engine::quantities::Hertz::new(50.0).unwrap(),max_freq:perty_engine::quantities::Hertz::new(2000.0).unwrap(),smoothing:perty_engine::quantities::NormalizedValue::new(0.3).unwrap()}} => IrNodeKind::PitchTracker{..},
    IrNodeKind::KeyboardPanner{settings:perty_engine::voice::KeyboardPannerSettings{spread:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),center:perty_engine::quantities::MidiNote::new(60).unwrap(),curve:perty_engine::controller::BipolarValue::new(0.0).unwrap(),invert:perty_engine::voice::Polarity::Normal}} => IrNodeKind::KeyboardPanner{..},
    IrNodeKind::FractalOsc{settings:perty_engine::voice::FractalOscSettings{roughness:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),spacing:perty_engine::quantities::NormalizedValue::new(0.11).unwrap(),dispersion:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),spread:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),level:perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),glide_time:perty_engine::quantities::Seconds::new(0.0).unwrap()}} => IrNodeKind::FractalOsc{..},
    IrNodeKind::Euclidean{settings:perty_engine::voice::EuclideanSettings{tempo:perty_engine::tempo::Bpm::DEFAULT,steps:perty_engine::voice::StepCount::new(16),pulses:perty_engine::voice::StepCount::new(4),rotation:perty_engine::voice::StepCount::new(0),swing:perty_engine::quantities::NormalizedValue::new(0.0).unwrap()}} => IrNodeKind::Euclidean{..},
    IrNodeKind::RandomGates{settings:perty_engine::voice::RandomGatesSettings{tempo:perty_engine::tempo::Bpm::DEFAULT,density:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),seed:perty_engine::voice::VoiceNoiseSeed::new(42),burst:perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),gate_len:perty_engine::quantities::NormalizedValue::new(0.5).unwrap()}} => IrNodeKind::RandomGates{..},
    IrNodeKind::TuringMachine{settings:perty_engine::voice::TuringMachineSettings{tempo:perty_engine::tempo::Bpm::DEFAULT,mutation:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),range:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),scale:perty_engine::voice::TuringScale::Chromatic,length:perty_engine::voice::StepCount::new(16)}} => IrNodeKind::TuringMachine{..},
    IrNodeKind::GranularOsc{settings:perty_engine::voice::GranularOscSettings{grain_size:perty_engine::quantities::Milliseconds::new(50.0).unwrap(),density:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),position:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),pos_spread:perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),pitch_spread:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),pan_spread:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),freeze:false,window:perty_engine::voice::GrainWindow::Hann,source:perty_engine::voice::GrainSource::Saw,level:perty_engine::quantities::Gain::new(1.0).unwrap(),glide_time:perty_engine::quantities::Seconds::new(0.0).unwrap()}} => IrNodeKind::GranularOsc{..},
    IrNodeKind::VocalTract{settings:perty_engine::voice::VocalTractSettings{tongue:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),constriction:perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),lips:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),length:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),nasality:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),breathiness:perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),level:perty_engine::quantities::NormalizedValue::new(0.8).unwrap()}} => IrNodeKind::VocalTract{..},
    IrNodeKind::SpatialPanner{settings:perty_engine::voice::SpatialPannerSettings{x:perty_engine::controller::BipolarValue::new(0.0).unwrap(),y:perty_engine::controller::BipolarValue::new(0.4).unwrap(),z:perty_engine::controller::BipolarValue::new(0.0).unwrap(),diffusion:perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),er_level:perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),direct_level:perty_engine::quantities::NormalizedValue::new(1.0).unwrap(),absorption:perty_engine::quantities::NormalizedValue::new(0.4).unwrap(),air_absorption:perty_engine::quantities::NormalizedValue::new(0.1).unwrap(),distance:perty_engine::quantities::NormalizedValue::new(1.0).unwrap()}} => IrNodeKind::SpatialPanner{..},
    IrNodeKind::Fof{settings:perty_engine::voice::FofSettings{vowel:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),formant_shift:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),skirt:perty_engine::quantities::NormalizedValue::new(0.3).unwrap(),bandwidth:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),breathiness:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),vibrato_rate:perty_engine::quantities::Hertz::new(5.5).unwrap(),vibrato_depth:perty_engine::quantities::PitchCents::new(0.0).unwrap(),unison_voices:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),unison_detune:perty_engine::quantities::PitchCents::new(15.0).unwrap(),unison_spread:perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),level:perty_engine::quantities::NormalizedValue::new(0.8).unwrap()}} => IrNodeKind::Fof{..},
    IrNodeKind::VoiceSynth{settings:perty_engine::voice::VoiceSynthSettings{vowel:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),formant_shift:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),breathiness:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),open_quotient:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),tilt:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),vibrato_rate:perty_engine::quantities::Hertz::new(5.5).unwrap(),vibrato_depth:perty_engine::quantities::PitchCents::new(0.0).unwrap(),unison_voices:perty_engine::quantities::NormalizedValue::new(0.0).unwrap(),unison_detune:perty_engine::quantities::PitchCents::new(15.0).unwrap(),unison_spread:perty_engine::quantities::NormalizedValue::new(0.7).unwrap(),level:perty_engine::quantities::NormalizedValue::new(0.8).unwrap()}} => IrNodeKind::VoiceSynth{..},
    IrNodeKind::SidOscillator{settings:perty_engine::voice::SidOscillatorSettings{noise_seed:perty_engine::voice::SidNoiseSeed::DEFAULT,freq_reg:perty_engine::voice::SidFrequencyRegister::DEFAULT,pw_reg:perty_engine::voice::SidPulseWidthRegister::DEFAULT,seq_len:perty_engine::voice::SidSequenceLength::DEFAULT,seq_rate:perty_engine::voice::SidSequenceRate::DEFAULT,waveform_steps:[perty_engine::voice::SidWaveformMask::DEFAULT;16],seq_freq_mask:perty_engine::voice::SidFrequencyMask::DEFAULT,frequency_steps:[perty_engine::voice::SidFrequencyRegister::DEFAULT;16],triangle:false,sawtooth:true,pulse:false,noise:false,track_pitch:true,test:false,ring_mod:false,hard_sync:false,model:perty_engine::voice::SidModel::Mos6581,clock:perty_engine::voice::SidClock::Pal,quality:perty_engine::voice::SidQuality::Fast,dc_block:true,level:perty_engine::quantities::Gain::new(1.0).unwrap(),glide_time:perty_engine::quantities::Seconds::new(0.0).unwrap(),seq_loop:false}} => IrNodeKind::SidOscillator{..},
    IrNodeKind::Oscillator{settings:perty_engine::voice::OscillatorSettings{waveform:perty_engine::voice::OscillatorWaveform::Sawtooth,frequency:perty_engine::quantities::Hertz::A4,detune:perty_engine::quantities::PitchCents::ZERO,octave:perty_engine::quantities::Semitones::ZERO,pulse_width:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),level:perty_engine::quantities::Gain::UNITY,phase:perty_engine::quantities::NormalizedValue::ZERO,fm_mode:perty_engine::voice::OscillatorFmMode::Exponential,fm_amount:perty_engine::controller::BipolarValue::MAX,unison_voices:perty_engine::voice::OscillatorUnisonCount::ONE,unison_detune:perty_engine::quantities::PitchCents::new(10.0).unwrap(),unison_spread:perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),unison_phase_random:perty_engine::quantities::NormalizedValue::ZERO,cross_mod_amount:perty_engine::quantities::NormalizedValue::ZERO,anti_alias:perty_engine::voice::OscillatorAntiAlias::PolyBlep,glide_time:perty_engine::quantities::Seconds::ZERO,seed:perty_engine::voice::VoiceNoiseSeed::from_identity(1)}} => IrNodeKind::Oscillator{..},
    IrNodeKind::MultimodeFilter{settings:perty_engine::voice::MultimodeFilterSettings{velocity_sensitivity:perty_engine::quantities::NormalizedValue::ZERO,mode:perty_engine::voice::FilterMode::Lowpass,model:perty_engine::voice::FilterModel::Standard,cutoff:perty_engine::quantities::Hertz::new(2400.0).unwrap(),resonance:perty_engine::quantities::NormalizedValue::new(0.24).unwrap(),key_tracking:perty_engine::quantities::NormalizedValue::ZERO,drive:perty_engine::quantities::Gain::UNITY,envelope_amount:perty_engine::controller::BipolarValue::ZERO,cutoff_mod:perty_engine::controller::BipolarValue::ZERO,morph:perty_engine::quantities::NormalizedValue::ZERO}} => IrNodeKind::MultimodeFilter{..},
    IrNodeKind::EnvelopeFollower {
        settings: perty_engine::voice::EnvelopeFollowerSettings {
            attack: perty_engine::quantities::Milliseconds::new(5.0).unwrap(),
            release: perty_engine::quantities::Milliseconds::new(50.0).unwrap(),
            sensitivity: perty_engine::quantities::NormalizedValue::new(0.5).unwrap(),
        },
    } => IrNodeKind::EnvelopeFollower { .. },
    IrNodeKind::MidSide { width: NormalizedValue::FULL, mid_gain: perty_engine::quantities::Gain::UNITY, side_gain: perty_engine::quantities::Gain::UNITY, rotation: perty_engine::controller::BipolarValue::ZERO, mix: NormalizedValue::FULL } => IrNodeKind::MidSide { .. },
    IrNodeKind::TiltEq {
        tilt: perty_engine::controller::BipolarValue::ZERO,
        center: CutoffFrequency::new(800.0).expect("positive"),
        mix: NormalizedValue::FULL,
    } => IrNodeKind::TiltEq { .. },
    IrNodeKind::HardClamp => IrNodeKind::HardClamp,
    IrNodeKind::Distortion {
        drive: perty_engine::quantities::NormalizedValue::ZERO,
        tone: perty_engine::quantities::NormalizedValue::FULL,
        mix: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::Distortion { .. },
    IrNodeKind::HardClipDistortion {
        drive: perty_engine::quantities::NormalizedValue::ZERO,
        tone: perty_engine::quantities::NormalizedValue::FULL,
        mix: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::HardClipDistortion { .. },
    IrNodeKind::TubeDistortion {
        drive: perty_engine::quantities::NormalizedValue::ZERO,
        tone: perty_engine::quantities::NormalizedValue::FULL,
        mix: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::TubeDistortion { .. },
    IrNodeKind::FoldbackDistortion {
        drive: perty_engine::quantities::NormalizedValue::ZERO,
        tone: perty_engine::quantities::NormalizedValue::FULL,
        mix: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::FoldbackDistortion { .. },
    IrNodeKind::BitcrushDistortion {
        drive: perty_engine::quantities::NormalizedValue::ZERO,
        tone: perty_engine::quantities::NormalizedValue::FULL,
        mix: perty_engine::quantities::NormalizedValue::FULL,
        bit_depth: perty_engine::quantities::BitDepth::DEFAULT,
    } => IrNodeKind::BitcrushDistortion { .. },
    IrNodeKind::VariableDistortion {
        drive: perty_engine::quantities::NormalizedValue::ZERO,
        tone: perty_engine::quantities::NormalizedValue::FULL,
        mix: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::VariableDistortion { .. },
    IrNodeKind::Delay {
        sync_division: None,
        mode: perty_engine::inserts::DelayMode::Mono,
        time_left: perty_engine::quantities::DelayTime::MIN,
        time_right: perty_engine::quantities::DelayTime::MIN,
        feedback: perty_engine::quantities::DelayFeedback::ZERO,
        mix: perty_engine::quantities::NormalizedValue::ZERO,
        tone: perty_engine::quantities::NormalizedValue::FULL,
    } => IrNodeKind::Delay { .. },
    IrNodeKind::Latency { frames: FrameCount::new(7) } => IrNodeKind::Latency { .. },
    IrNodeKind::Compressor { settings: perty_engine::dynamics::CompressorSettings::default() } => IrNodeKind::Compressor { .. },
    IrNodeKind::Sampler {
        pitch_tracking: perty_engine::sample::PitchTracking::Follow,
        fine_tune: perty_engine::quantities::Cents::ZERO,
        map: perty_engine::sample::SampleMapRef::new(0),
        level: level(1.0),
        velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
        start_offset: perty_engine::quantities::NormalizedValue::ZERO,
        play_mode: perty_engine::sample::PlayMode::Sustain,
        direction: perty_engine::sample::PlayDirection::Forward,
    } => IrNodeKind::Sampler { .. },
    IrNodeKind::NoteSampler {
        pitch_tracking: perty_engine::sample::PitchTracking::Follow,
        fine_tune: perty_engine::quantities::Cents::ZERO,
        map: perty_engine::sample::SampleMapRef::new(0),
        level: level(1.0),
        velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
        start_offset: perty_engine::quantities::NormalizedValue::ZERO,
        play_mode: perty_engine::sample::PlayMode::Sustain,
        direction: perty_engine::sample::PlayDirection::Forward,
    } => IrNodeKind::NoteSampler { .. },
    IrNodeKind::Envelope {
        attack: Seconds::new(0.01).expect("finite"),
        decay: Seconds::new(0.1).expect("finite"),
        sustain: NormalizedValue::new(0.7).expect("in range"),
        release: Seconds::new(0.2).expect("finite"),
        velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
        shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
    } => IrNodeKind::Envelope { .. },
    IrNodeKind::AuxEnvelope {
        attack: Seconds::new(0.01).expect("finite"),
        decay: Seconds::new(0.1).expect("finite"),
        sustain: NormalizedValue::new(0.7).expect("in range"),
        release: Seconds::new(0.2).expect("finite"),
        velocity_sensitivity: perty_engine::quantities::NormalizedValue::FULL,
        shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
    } => IrNodeKind::AuxEnvelope { .. },
    IrNodeKind::Filter {
        cutoff: CutoffFrequency::new(1_000.0).expect("positive"),
        resonance: Resonance::BUTTERWORTH,
    } => IrNodeKind::Filter { .. },
    IrNodeKind::Amplifier => IrNodeKind::Amplifier,
    IrNodeKind::Monitor => IrNodeKind::Monitor,
    IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: perty_engine::ir::LfoWaveform::Sine,
        rate: perty_engine::quantities::Hertz::ONE,
        depth: NormalizedValue::FULL,
        phase_offset: perty_engine::quantities::PhaseOffset::ZERO,
        polarity: perty_engine::ir::LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    } => IrNodeKind::Lfo { .. },
    IrNodeKind::FeedbackDelay => IrNodeKind::FeedbackDelay,
    IrNodeKind::VoiceAmplifier { level: perty_engine::quantities::Amplitude::UNITY, pan: perty_engine::controller::BipolarValue::ZERO, cv_bipolar: false } => IrNodeKind::VoiceAmplifier { .. },
    IrNodeKind::VoiceOutput { master: perty_engine::quantities::NormalizedValue::FULL, pan: perty_engine::controller::BipolarValue::ZERO, muted: false, limiting: perty_engine::output::OutputLimiting::SoftKnee, dither: false } => IrNodeKind::VoiceOutput { .. },
    IrNodeKind::StereoVelocityScaler { sensitivity: perty_engine::quantities::NormalizedValue::FULL } => IrNodeKind::StereoVelocityScaler { .. },
    IrNodeKind::StereoMonitor => IrNodeKind::StereoMonitor,
    IrNodeKind::StereoToMono => IrNodeKind::StereoToMono,
    IrNodeKind::Output => IrNodeKind::Output,
}

#[test]
fn every_kernel_admits_exactly_one_channel_on_every_port() {
    // ADR-0041 clause 12's exemption, **checked** rather than assumed: a kernel whose
    // ports admit only one channel is tested at one, with a test asserting that its port
    // table admits only one. That is every authored kind but two — the compiler's own
    // widening is the one operation that writes more — so the obligation to test at two
    // channels does not reach them, and this is what says so. The exceptions are the mixer
    // stages — the mix channel and the sum (`SOUND-INV-031`), the balance, the trim, the
    // soft clip and the hard clamp (`SOUND-INV-032`) — whose every port admits exactly two:
    // `tests/mix_channel.rs` and `tests/mix_stages.rs` test those kernels at two and hold
    // their port tables to two, which is the same shape of check in the other direction.
    for kind in catalog() {
        // The output node has no kernel: it declares one input port carrying the
        // **stream's** layout, and what reads that region is the boundary copy rather
        // than a kernel that would have to step frames. Clause 12 is an obligation on
        // kernels, so this is the one kind it does not reach.
        if matches!(kind, IrNodeKind::Output) {
            continue;
        }
        if kind == IrNodeKind::StereoToMono {
            for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
                let ports = perty_engine::node::ports(kind, layout);
                assert_eq!(ports.len(), 2);
                for port in ports {
                    assert_eq!(
                        port.layout(),
                        match port.direction() {
                            PortDirection::Input => ChannelLayout::Stereo,
                            PortDirection::Output => ChannelLayout::Mono,
                        }
                    );
                }
            }
            continue;
        }
        if matches!(kind, IrNodeKind::VoiceOutput { .. }) {
            use ChannelLayout::{Mono, Stereo};
            use PortDirection::{Input, Output};
            for stream in [Mono, Stereo] {
                let ports: Vec<_> = perty_engine::node::ports(kind, stream)
                    .iter()
                    .map(|port| (port.direction(), port.id(), port.layout()))
                    .collect();
                assert_eq!(
                    ports,
                    [
                        (Input, PortId::FIRST, Stereo),
                        (Input, PortId::new(1), Mono),
                        (Input, PortId::new(2), Mono),
                        (Output, PortId::FIRST, Stereo),
                    ]
                );
            }
            continue;
        }
        let admitted = if matches!(
            kind,
            IrNodeKind::Channel { .. }
                | IrNodeKind::Mix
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
                | IrNodeKind::TiltEq { .. }
                | IrNodeKind::Distortion { .. }
                | IrNodeKind::HardClipDistortion { .. }
                | IrNodeKind::TubeDistortion { .. }
                | IrNodeKind::FoldbackDistortion { .. }
                | IrNodeKind::BitcrushDistortion { .. }
                | IrNodeKind::VariableDistortion { .. }
                | IrNodeKind::Delay { .. }
                | IrNodeKind::Compressor { .. }
                | IrNodeKind::FeedbackDelay
                | IrNodeKind::StereoMonitor
                | IrNodeKind::StereoVelocityScaler { .. }
                | IrNodeKind::LaneGate { .. }
        ) {
            ChannelLayout::Stereo
        } else {
            ChannelLayout::Mono
        };
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            for port in perty_engine::node::ports(kind, layout) {
                assert_eq!(
                    port.layout(),
                    admitted,
                    "{kind:?} declares a {:?} port in a {layout:?} stream; it now admits \
                     another channel count and owes a test at every count its ports admit",
                    port.layout()
                );
            }
        }
    }

    // And the output node's own premise, stated rather than skipped: its port follows
    // the stream, which is the signal the widening produces.
    for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        let ports = perty_engine::node::ports(IrNodeKind::Output, layout);
        assert_eq!(ports.len(), 1, "the output declares one input port");
        assert_eq!(
            ports.first().map(|port| port.layout()),
            Some(layout),
            "and it carries the stream's layout"
        );
    }
}

#[test]
fn a_stereo_output_into_a_narrower_port_is_refused_as_a_layout_mismatch() {
    // Until `P08-S001` every node kind produced mono, so the *refusing* direction of the
    // layout rule — anything into a narrower port — could not be built, and a test held that
    // premise so the day a kind declared a stereo output the case would be written with it.
    // That day is the mix channel's (`SOUND-INV-031`): its stereo output into a **mono**
    // stream's output port is exactly the edge `SOUND-INV-014` refuses rather than
    // down-mixing, and the refusal names the edge, both endpoints and both layouts.
    const CHANNEL: NodeId = NodeId::new(40);
    let stereo_into_mono = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(
            CHANNEL,
            IrNodeKind::Channel {
                fader: level(1.0),
                pan: perty_engine::controller::BipolarValue::ZERO,
                muted: false,
            },
            ExecutionScope::Channel(ChannelTag::FIRST),
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (CHANNEL, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (CHANNEL, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable, and refused at compilation");
    let error = common::refuse(&stereo_into_mono, profile(256, ChannelLayout::Mono));
    match error {
        CompileError::LayoutMismatch {
            source_node,
            source_layout,
            target_node,
            target_layout,
            ..
        } => {
            assert_eq!(
                (source_node, source_layout),
                (CHANNEL, ChannelLayout::Stereo)
            );
            assert_eq!((target_node, target_layout), (OUTPUT, ChannelLayout::Mono));
        }
        other => panic!("refused as {other:?}, not as a layout mismatch"),
    }
    // And the same plan into a stereo stream is admitted: the mismatch is the stream's.
    let _ = common::admit(&stereo_into_mono, profile(256, ChannelLayout::Stereo));
    // The premise the old test held still holds for every other kind, in
    // `every_kernel_admits_exactly_one_channel_on_every_port` above.
}

#[test]
fn a_gain_scales_the_signal_patched_into_it() {
    let ir = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(
            GAIN,
            IrNodeKind::Gain {
                factor: factor(0.25),
            },
            ExecutionScope::Global,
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
        .expect("readable plan");

    let plan = compile(&ir, &RenderConfig::new(profile(256, ChannelLayout::Mono)))
        .into_plan()
        .expect("a source through a gain into an output is admissible");
    let rendered = render_offline(plan, FrameCount::new(64), PlanPosition::ZERO, &[])
        .expect("the plan renders");

    assert!(
        rendered
            .iter()
            .all(|sample| (*sample - 0.125).abs() < f32::EPSILON),
        "0.5 through a gain of 0.25 is 0.125, which also proves the gain ran *after* its source"
    );
}

#[test]
fn the_schedule_is_a_function_of_identity_not_declaration_order() {
    // ADR-0005 clause 3 needs the assignment to be a pure function of the plan, and the
    // schedule is what it is computed from. Two declaration orders of one graph must
    // therefore render the same bytes.
    let forward = GraphIr::builder()
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .node(
            GAIN,
            IrNodeKind::Gain {
                factor: factor(0.25),
            },
            ExecutionScope::Global,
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
        .expect("readable plan");
    let reversed = GraphIr::builder()
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .node(
            GAIN,
            IrNodeKind::Gain {
                factor: factor(0.25),
            },
            ExecutionScope::Global,
        )
        .node(SOURCE, constant(0.5), ExecutionScope::Global)
        .connect(
            (GAIN, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SOURCE, PortId::FIRST),
            (GAIN, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    let render = |ir: &GraphIr| {
        let plan = compile(ir, &RenderConfig::new(profile(256, ChannelLayout::Mono)))
            .into_plan()
            .expect("admissible");
        render_offline(plan, FrameCount::new(64), PlanPosition::ZERO, &[]).expect("renders")
    };

    assert_eq!(
        render(&forward).as_slice(),
        render(&reversed).as_slice(),
        "reordering the node list must not change a single sample"
    );
}

#[test]
fn a_long_chain_compiles_without_scanning_the_graph_per_node() {
    // Four thousand gains in a line — well inside the default `max_nodes` of 16 384.
    // The naive form of these passes scans every edge for every node, which is sixteen
    // million comparisons per pass for a graph the profile explicitly admits. Indexed,
    // it is linear. This test asserts the result rather than the time, because a timing
    // assertion on this machine measures the background load; what it does is make a
    // regression to the quadratic form take minutes instead of milliseconds.
    const LINKS: u32 = 4_096;

    let mut builder = GraphIr::builder().node(SOURCE, constant(0.5), ExecutionScope::Global);
    let mut previous = SOURCE;
    for step in 0..LINKS {
        let id = NodeId::new(100 + step);
        builder = builder
            .node(
                id,
                IrNodeKind::Gain {
                    factor: factor(1.0),
                },
                ExecutionScope::Global,
            )
            .connect(
                (previous, PortId::FIRST),
                (id, PortId::FIRST),
                SignalDomain::Audio,
            );
        previous = id;
    }
    let ir = builder
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (previous, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");

    let plan = compile(&ir, &RenderConfig::new(profile(256, ChannelLayout::Mono)))
        .into_plan()
        .expect("a long chain is admissible");
    let rendered = render_offline(plan, FrameCount::new(64), PlanPosition::ZERO, &[])
        .expect("the plan renders");

    assert!(
        rendered
            .iter()
            .all(|sample| (*sample - 0.5).abs() < f32::EPSILON),
        "unity gains pass the source through, which also proves the schedule ordered all \
         {LINKS} of them"
    );
}

#[test]
fn fan_out_order_is_identity_ordered_too() {
    // One source feeding two gains, with the two cables declared in both orders. If the
    // schedule followed edge declaration order, these would assign different buffer
    // slots and emit a different operation list for the same graph.
    let plan_for = |swapped: bool| {
        let mut builder = GraphIr::builder()
            .node(SOURCE, constant(0.5), ExecutionScope::Global)
            .node(
                GAIN,
                IrNodeKind::Gain {
                    factor: factor(0.25),
                },
                ExecutionScope::Global,
            )
            .node(
                SECOND_GAIN,
                IrNodeKind::Gain {
                    factor: factor(0.5),
                },
                ExecutionScope::Global,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global);
        let first = (SOURCE, PortId::FIRST);
        let (a, b) = if swapped {
            (SECOND_GAIN, GAIN)
        } else {
            (GAIN, SECOND_GAIN)
        };
        builder = builder
            .connect(first, (a, PortId::FIRST), SignalDomain::Audio)
            .connect(first, (b, PortId::FIRST), SignalDomain::Audio)
            .connect(
                (GAIN, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
        let ir = builder.build().expect("readable plan");
        compile(&ir, &RenderConfig::new(profile(256, ChannelLayout::Mono)))
            .into_plan()
            .expect("admissible")
    };

    assert_eq!(
        plan_for(false).ops(),
        plan_for(true).ops(),
        "swapping two equivalent cables must not change the compiled operation list"
    );
}
