//! `SOUND-INV-027` inside the crate: the LFO kernel's shapes, the pre-pass's reset, and
//! the one-advance rule, `P07-S001`.
//!
//! In-crate for the reasons `kernel_tests` and `voice_tests` are: a kernel's shape is only
//! observable by calling it, a modulator's phase after a steal is a state record the public
//! API does not expose, and the slot's smoothing seam is test-only. `tests/modulation.rs`
//! holds everything the public API can hold, on rendered bits.

use crate::compile::{RenderConfig, compile};
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, LfoPolarity, LfoWaveform, ModulationDepth, ModulationUnit,
    NodeId, PortId, SignalDomain, StealingPolicy, parameters,
};
use crate::node::AMPLIFIER_CONTROL;
use crate::node::kernels::{
    ControlIndex, InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, TimedControl, lfo,
};
use crate::offline::render_offline;
use crate::plan::CompiledPlan;
use crate::profile::HostProfile;
use crate::publish::PublicationArbiter;
use crate::quantities::{
    Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
    ParameterValue, PhaseOffset, SampleRate, Seconds, Velocity,
};
use crate::render::{AudioBlockMut, PreparedRenderer};
use crate::schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent};
use crate::stream::StreamControl;
use crate::time::{
    FrameCount, PlanPosition, QUANTUM_FRAMES, QuantumOffset, SampleTime, StreamAnchor,
};

const Q: usize = QUANTUM_FRAMES as usize;
const RATE: f32 = 48_000.0;
const BLOCK: usize = 256;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

const SOURCE: NodeId = NodeId::new(1);
const ENVELOPE: NodeId = NodeId::new(2);
const AMPLIFIER: NodeId = NodeId::new(3);
const OUTPUT: NodeId = NodeId::new(4);
const LFO: NodeId = NodeId::new(10);
const SECOND_LFO: NodeId = NodeId::new(11);
const CONSTANT: NodeId = NodeId::new(20);

fn prepared(waveform: LfoWaveform, polarity: LfoPolarity, offset: f32) -> PreparedNode {
    PreparedNode::Lfo {
        assignment_scope: None,
        retrigger_enabled: false,
        seconds_per_frame: 1.0 / f64::from(RATE),
        sample_rate: RATE,
        synced_cycles_per_frame: None,
        sync_division: None,
        waveform,
        polarity,
        phase_offset: f64::from(offset),
        rate: Hertz::ONE,
        depth: NormalizedValue::FULL,
        seed: None,
    }
}

/// One quantum of the kernel, at `rate` hertz and `depth`, with the controls given.
fn run(
    prepared: &PreparedNode,
    state: &mut NodeState,
    rate: f32,
    depth: f32,
    controls: &[TimedControl],
) -> Vec<f32> {
    let mut out = vec![0.0; Q];
    let mut ramps = vec![rate; Q];
    ramps.extend(std::iter::repeat_n(depth, Q));
    let mut io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out,
        channels: ChannelLayout::Mono,
        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
        timeline: crate::time::QuantumTimeline::linear(None),
        controls,
        ramps: &ramps,
        samples: &[],
        scripts: crate::script::ScriptResources::default(),
        history: &mut [],
    };
    lfo(prepared, state, &mut io);
    out
}

/// One period per quantum: frame `k` reads position `k / Q`.
const PERIOD_PER_QUANTUM: f32 = RATE / Q as f32;

#[test]
fn each_deterministic_shape_traces_v1s_arithmetic_over_one_period() {
    // At one period per quantum frame `k` is position `k / 64`, so the quarter, half and
    // three-quarter points are frames 16, 32 and 48 — where the four shapes differ most.
    let cases: [(LfoWaveform, [f32; 4]); 4] = [
        (LfoWaveform::Sine, [0.0, 1.0, 0.0, -1.0]),
        (LfoWaveform::Triangle, [-1.0, 0.0, 1.0, 0.0]),
        (LfoWaveform::Sawtooth, [-1.0, -0.5, 0.0, 0.5]),
        (LfoWaveform::Square, [1.0, 1.0, -1.0, -1.0]),
    ];
    for (waveform, expected) in cases {
        let prepared = prepared(waveform, LfoPolarity::Bipolar, 0.0);
        let mut state = NodeState::initial(&prepared);
        let out = run(&prepared, &mut state, PERIOD_PER_QUANTUM, 1.0, &[]);
        for (frame, want) in [0, 16, 32, 48].into_iter().zip(expected) {
            assert!(
                (out[frame] - want).abs() < 1e-6,
                "{waveform:?} frame {frame}: {} against {want}",
                out[frame]
            );
        }
        // And the phase came back to where it started, one period on.
        let NodeState::Lfo(memory) = state else {
            panic!("an LFO keeps its phase")
        };
        let phase = memory.phase;
        assert!(phase.abs() < 1e-9 || (1.0 - phase) < 1e-9, "phase {phase}");
    }
}

#[test]
fn the_unipolar_polarity_folds_the_shape_and_the_depth_scales_it() {
    let prepared = prepared(LfoWaveform::Sine, LfoPolarity::Unipolar, 0.0);
    let mut state = NodeState::initial(&prepared);
    let out = run(&prepared, &mut state, PERIOD_PER_QUANTUM, 0.5, &[]);
    // Bipolar 0, 1, 0, −1 folds to 0.5, 1, 0.5, 0; at half depth, 0.25, 0.5, 0.25, 0.
    for (frame, want) in [0, 16, 32, 48].into_iter().zip([0.25, 0.5, 0.25, 0.0]) {
        assert!(
            (out[frame] - want).abs() < 1e-6,
            "frame {frame}: {} against {want}",
            out[frame]
        );
    }
}

#[test]
fn the_phase_offset_is_applied_where_the_shape_is_read_and_a_reset_restarts_the_cycle() {
    // A quarter turn puts the sine's peak at the first frame; a reset at frame 40 puts it
    // there again, which is the offset surviving the reset rather than being consumed by it.
    let prepared = prepared(LfoWaveform::Sine, LfoPolarity::Bipolar, 0.25);
    let mut state = NodeState::initial(&prepared);
    let reset = [TimedControl::parameter(
        QuantumOffset::new(40).expect("inside the quantum"),
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let out = run(&prepared, &mut state, PERIOD_PER_QUANTUM, 1.0, &reset);
    assert!(
        (out[0] - 1.0).abs() < 1e-6,
        "the offset puts the peak first"
    );
    assert!((out[16]).abs() < 1e-6, "a quarter on, the zero crossing");
    assert!(
        (out[40] - 1.0).abs() < 1e-6,
        "the reset restarts the cycle: {}",
        out[40]
    );
    assert!((out[56]).abs() < 1e-6, "and the cycle continues from there");
}

#[test]
fn the_rate_is_read_per_frame_from_the_ramps() {
    // Zero for the first half, then one period per quantum: the phase stays put, then
    // moves. A rate read once per quantum would move from the first frame.
    let prepared = prepared(LfoWaveform::Sawtooth, LfoPolarity::Bipolar, 0.0);
    let mut state = NodeState::initial(&prepared);
    let mut out = vec![0.0; Q];
    let mut ramps = vec![0.0_f32; Q / 2];
    ramps.extend(std::iter::repeat_n(PERIOD_PER_QUANTUM, Q / 2));
    ramps.extend(std::iter::repeat_n(1.0, Q));
    let mut io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out,
        channels: ChannelLayout::Mono,
        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
        timeline: crate::time::QuantumTimeline::linear(None),
        controls: &[],
        ramps: &ramps,
        samples: &[],
        scripts: crate::script::ScriptResources::default(),
        history: &mut [],
    };
    lfo(&prepared, &mut state, &mut io);
    assert!(
        out[..Q / 2].iter().all(|s| (*s + 1.0).abs() < 1e-6),
        "held at the start"
    );
    assert!(
        (out[Q / 2 + 16] + 0.5).abs() < 1e-6,
        "then a quarter period on: {}",
        out[Q / 2 + 16]
    );
}

#[test]
fn a_random_shape_reaches_the_kernel_as_silence() {
    // Validation refuses it; the arm exists because the match is exhaustive, and it must
    // not invent a stream.
    for waveform in [LfoWaveform::SampleAndHold, LfoWaveform::SmoothRandom] {
        let prepared = prepared(waveform, LfoPolarity::Bipolar, 0.0);
        let mut state = NodeState::initial(&prepared);
        let out = run(&prepared, &mut state, PERIOD_PER_QUANTUM, 1.0, &[]);
        assert!(out.iter().all(|s| *s == 0.0), "{waveform:?}");
    }
}

// --- the pre-pass ---------------------------------------------------------------------------

fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(RATE).expect("valid rate"),
        FrameCount::new(BLOCK as u64),
        ChannelLayout::Mono,
    )
    .expect("valid harness profile")
}

fn admit(ir: &GraphIr) -> CompiledPlan {
    compile(ir, &RenderConfig::new(profile()))
        .into_plan()
        .expect("the plan fits this profile")
}

fn constant_source(offset: f32) -> IrNodeKind {
    IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform: LfoWaveform::Sine,
        rate: Hertz::ZERO,
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::new(offset).expect("in range"),
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    }
}

#[test]
fn a_modulated_row_advances_once_per_quantum_after_its_composition() {
    // LFO A at rate zero and a quarter turn is a constant one; its edge of half a unit into
    // LFO B's depth retargets that depth from a half to one. B at rate zero and a quarter
    // turn is a constant one scaled by its depth, patched into an amplifier over a constant
    // — so the render **is** B's depth segment, frame for frame. Under a two-quantum
    // segment the first rendered quantum climbs from a half to three quarters and the
    // second to one; a row advanced both before and after its composition would reach one
    // by the end of the first.
    let ir = GraphIr::builder()
        .node(LFO, constant_source(0.25), ExecutionScope::Global)
        .node(
            SECOND_LFO,
            IrNodeKind::Lfo {
                restart_on_assignment: false,
                waveform: LfoWaveform::Sine,
                rate: Hertz::ZERO,
                depth: NormalizedValue::new(0.5).expect("in range"),
                phase_offset: PhaseOffset::new(0.25).expect("in range"),
                polarity: LfoPolarity::Bipolar,
                tempo_sync: None,
                seed: None,
            },
            ExecutionScope::Global,
        )
        .node(
            CONSTANT,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (CONSTANT, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SECOND_LFO, PortId::FIRST),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SECOND_LFO, parameters::LFO_DEPTH),
            ModulationDepth::new(ModulationUnit::Normalized, 0.5).expect("finite"),
        )
        .build()
        .expect("a readable plan");
    let plan = admit(&ir);
    let depth = plan
        .resolve_parameter(SECOND_LFO, parameters::LFO_DEPTH)
        .expect("the LFO declares a depth");
    let (_control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    renderer.smooth_over(depth, 2 * QUANTUM_FRAMES);
    let mut out = vec![0.0_f32; 4 * Q];
    let block = AudioBlockMut::new(&mut out, 4 * Q, ChannelLayout::Mono).expect("a mono block");
    crate::render::Renderer::render(&mut renderer, block, crate::render::TimedEvents::EMPTY)
        .expect("renders");
    // Output quantum `n + 1` is engine quantum `n`: the primed quantum is silence.
    assert!(out[..Q].iter().all(|s| *s == 0.0));
    let first = &out[Q..2 * Q];
    let second = &out[2 * Q..3 * Q];
    let third = &out[3 * Q..];
    for k in 0..Q {
        let want = 0.5 + 0.5 * (k + 1) as f32 / (2 * Q) as f32;
        assert!(
            (first[k] - want).abs() < 1e-5,
            "first quantum, frame {k}: {} against {want}",
            first[k]
        );
        let want = 0.75 + 0.5 * (k + 1) as f32 / (2 * Q) as f32;
        assert!(
            (second[k] - want).abs() < 1e-5,
            "second quantum, frame {k}: {} against {want}",
            second[k]
        );
    }
    assert!(
        third.iter().all(|s| (*s - 1.0).abs() < 1e-6),
        "the segment ended on its target"
    );
    assert!(
        first[Q - 1] < 0.8,
        "the first quantum ends short of the target: {}",
        first[Q - 1]
    );
}

/// A pitched voice with a voice-scope LFO on its frequency, two compiled voices, stealing
/// the oldest with V1's fade.
fn stealing_voice_with_lfo(restart_on_assignment: bool) -> CompiledPlan {
    stealing_voice_from(lfo_builder(restart_on_assignment, ExecutionScope::Voice))
}

fn lfo_builder(restart_on_assignment: bool, scope: ExecutionScope) -> crate::ir::GraphIrBuilder {
    GraphIr::builder().node(
        LFO,
        IrNodeKind::Lfo {
            restart_on_assignment,
            waveform: LfoWaveform::Sine,
            rate: Hertz::new(2.0).expect("finite"),
            depth: NormalizedValue::FULL,
            phase_offset: PhaseOffset::ZERO,
            polarity: LfoPolarity::Bipolar,
            tempo_sync: None,
            seed: None,
        },
        scope,
    )
}

fn stealing_voice_from(builder: crate::ir::GraphIrBuilder) -> CompiledPlan {
    voice_with_policy(
        builder,
        StealingPolicy::Oldest {
            fade: FrameCount::new(128),
        },
    )
}

fn voice_with_policy(builder: crate::ir::GraphIrBuilder, stealing: StealingPolicy) -> CompiledPlan {
    voice_at_rate(builder, stealing, crate::oversampling::InstrumentRate::Base)
}

fn voice_at_rate(
    builder: crate::ir::GraphIrBuilder,
    stealing: StealingPolicy,
    rate: crate::oversampling::InstrumentRate,
) -> CompiledPlan {
    let ir = builder
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).expect("finite"),
                amplitude: Amplitude::new(0.25).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.002).expect("finite"),
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.004).expect("finite"),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            ModulationDepth::new(ModulationUnit::Semitones, 2.0).expect("finite"),
        )
        .instrument_scope(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().expect("prepares"),
            Seconds::ZERO,
            rate,
        )
        .declaring(crate::ir::PlanDeclarations {
            note_producers: vec![crate::ir::NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(2),
            stealing,
            ..crate::ir::PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan");
    let outcome = compile(&ir, &RenderConfig::new(profile()));
    let reported = match outcome
        .report()
        .row(crate::report::ResourceField::MutableStateBytes)
        .expect("row")
        .requested()
    {
        crate::report::ResourceAmount::Bytes(bytes) => bytes.get(),
        other => panic!("mutable bytes: {other:?}"),
    };
    let plan = admit(&ir);
    assert_eq!(
        plan.script_bytes_held() as u64,
        ir.script_bytes(),
        "immutable script allocation matches its charge"
    );
    let (_, renderer) = StreamControl::open(plan.clone(), ORIGIN).expect("stream");
    assert_eq!(
        renderer.slot_bytes_held() as u64
            + renderer.ramp_table_bytes_held() as u64
            + renderer.history_bytes_held() as u64
            + u64::from(renderer.prepared_record_count().get())
                * crate::node::state_bytes_per_node(),
        reported,
        "snapshots and per-voice slots are charged exactly"
    );
    plan
}

fn note_on(plan: &CompiledPlan, key: u8, at: u64) -> PlanEvent {
    PlanEvent::new(
        PlanPosition::new(at),
        CompiledPayload::NoteOn {
            slot: plan.resolve_note(ENVELOPE).expect("playable"),
            key: MidiNote::new(key).expect("a keyboard position"),
            velocity: Velocity::FULL,
        },
    )
}

fn note_off(plan: &CompiledPlan, key: u8, at: u64) -> PlanEvent {
    PlanEvent::new(
        PlanPosition::new(at),
        CompiledPayload::NoteOff {
            slot: plan.resolve_note(ENVELOPE).expect("playable"),
            key: MidiNote::new(key).expect("a keyboard position"),
        },
    )
}

/// Render `quanta` quanta of the plan through the compiled scheduler and hand back the
/// renderer, whose state records are then readable.
fn render_through(
    plan: &CompiledPlan,
    events: &[PlanEvent],
    quanta: usize,
) -> (PreparedRenderer, usize) {
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(plan, events).expect("the stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
    let mut done = 0;
    let frames = quanta * Q;
    while done < frames {
        let this = BLOCK.min(frames - done);
        let mut samples = vec![0.0_f32; this];
        let output =
            AudioBlockMut::new(&mut samples, this, ChannelLayout::Mono).expect("a shaped block");
        scheduler
            .render(&mut renderer, &mut arbiter, output)
            .expect("the stream renders");
        done += this;
    }
    (renderer, scheduler.released_after_steal())
}

fn lfo_phases(renderer: &PreparedRenderer) -> Vec<f64> {
    renderer
        .node_states()
        .iter()
        .filter_map(|state| match state {
            NodeState::Lfo(memory) => Some(memory.phase),
            _ => None,
        })
        .collect()
}

#[test]
fn a_control_script_defers_a_steal_reset_to_the_next_quantum_for_only_that_voice() {
    use crate::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    let program = ScriptIdentity::new(LFO, ScriptStateId::new(1), ProjectSeed::new(2))
        .compile_control(
            "param a = 0\nparam b = 0\nparam c = 0\nparam d = 0\nparam fifth = 0\nout = rand(0, 1) + accum(0.125) + a + b + c + d + fifth",
            SampleRate::new(RATE).expect("rate"),
            &[],
        )
        .expect("program");
    let plan = stealing_voice_from(GraphIr::builder().script(program, ExecutionScope::Voice));
    let q = Q as u64;
    let held = [note_on(&plan, 60, 0), note_on(&plan, 67, q)];
    let stolen = [held[0], held[1], note_on(&plan, 72, 4 * q + 5)];
    let states = |events: &[PlanEvent], quanta| {
        render_through(&plan, events, quanta)
            .0
            .node_states()
            .iter()
            .filter_map(|state| {
                if let NodeState::Script {
                    registers,
                    seed,
                    reset_pending,
                    voice,
                    ..
                } = state
                {
                    Some((*registers, *seed, *reset_pending, *voice))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let pending = states(&stolen, 8);
    let control = states(&held, 8);
    assert_eq!(pending.len(), 2);
    assert_ne!(pending[0].1, pending[1].1, "voice seeds are distinct");
    assert!(pending[0].2, "reset at 6Q+5 waits for the next boundary");
    assert_eq!(pending[0].0, control[0].0, "no partial-quantum evaluation");
    assert_eq!(pending[1], control[1], "the other voice is untouched");
    let reset = states(&stolen, 9);
    let fresh = states(&held, 2);
    assert_eq!(reset[0], fresh[0], "one evaluation from the original seed");
    assert_eq!(reset[1], states(&held, 9)[1], "the other voice continues");
}

#[test]
fn reassignment_restarts_only_the_released_voices_lfo() {
    for restart in [false, true] {
        let plan = stealing_voice_with_lfo(restart);
        let held = [
            note_on(&plan, 60, 0),
            note_on(&plan, 67, 327),
            note_off(&plan, 60, 24000),
        ];
        let reused = [held[0], held[1], held[2], note_on(&plan, 60, 54000)];
        let measure = |events: &[PlanEvent]| {
            let (renderer, steals) = render_through(&plan, events, 848);
            assert_eq!(steals, 0);
            lfo_phases(&renderer)
        };
        let control = measure(&held);
        let assigned = measure(&reused);
        assert_eq!(control.len(), 2);
        assert_eq!(assigned[1], control[1]);
        assert!((control[0] - assigned[0] - if restart { 0.25 } else { 0.0 }).abs() < 1e-9);
    }
}

#[test]
fn assignment_reaches_an_ordinary_clock_in_the_main_schedule() {
    let clock = IrNodeKind::Lfo {
        restart_on_assignment: true,
        waveform: LfoWaveform::Sine,
        rate: Hertz::new(2.0).unwrap(),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: None,
    };
    let plan = stealing_voice_from(
        GraphIr::builder()
            .node(LFO, clock, ExecutionScope::Voice)
            .node(SECOND_LFO, clock, ExecutionScope::Voice),
    );
    let held = [
        note_on(&plan, 60, 0),
        note_on(&plan, 67, 327),
        note_off(&plan, 60, 24000),
    ];
    let reused = [held[0], held[1], held[2], note_on(&plan, 60, 54000)];
    let control = lfo_phases(&render_through(&plan, &held, 848).0);
    let actual = lfo_phases(&render_through(&plan, &reused, 848).0);
    assert_eq!(actual.len(), 4);
    let shifted = actual
        .iter()
        .zip(control)
        .filter(|(a, b)| (b - **a - 0.25).abs() < 1e-9)
        .count();
    assert_eq!(
        shifted, 2,
        "the modulation source and the ordinary clock both restart"
    );
}

#[test]
fn instrument_assignment_restart_requires_a_declared_group() {
    use crate::logical::{LogicalInstrumentIdentity, ProjectNamespace};
    let instrument =
        LogicalInstrumentIdentity::new(ProjectNamespace::from_bytes([5; 16]), 1).unwrap();
    for restart in [false, true] {
        let ir = lfo_builder(restart, ExecutionScope::InstrumentVoice(instrument))
            .build()
            .unwrap();
        let result = crate::ir::voice_groups::validate(&ir);
        if restart {
            assert_eq!(
                result,
                Err(crate::ir::VoiceGroupError::MissingGroup { node: LFO })
            );
        } else {
            assert_eq!(result, Ok(()));
        }
    }
}

#[test]
fn same_key_retrigger_restarts_only_the_opted_in_assigned_voice() {
    for restart in [false, true] {
        let plan = voice_with_policy(
            lfo_builder(restart, ExecutionScope::Voice),
            StealingPolicy::SameNote {
                fade: FrameCount::new(128),
            },
        );
        let events = [
            note_on(&plan, 60, 0),
            note_on(&plan, 67, 319),
            note_on(&plan, 60, 530),
        ];
        let control = lfo_phases(&render_through(&plan, &events[..2], 16).0);
        let actual = lfo_phases(&render_through(&plan, &events, 16).0);
        assert_eq!(actual[1], control[1]);
        let phase_shift = if restart {
            530.0 * 2.0 / f64::from(RATE)
        } else {
            0.0
        };
        assert!((control[0] - actual[0] - phase_shift).abs() < 1e-9);
    }
}

#[test]
fn an_opted_in_lfo_starts_at_zero_after_the_steal_fade() {
    let plan = stealing_voice_with_lfo(true);
    let events = [
        note_on(&plan, 60, 0),
        note_on(&plan, 67, 319),
        note_on(&plan, 72, 530),
    ];
    let control = lfo_phases(&render_through(&plan, &events[..2], 16).0);
    let actual = lfo_phases(&render_through(&plan, &events, 16).0);
    assert_eq!(actual[1], control[1]);
    let elapsed = 530 + 128;
    assert!((control[0] - actual[0] - f64::from(elapsed) * 2.0 / f64::from(RATE)).abs() < 1e-9);
}

#[test]
fn assignments_on_one_replica_leave_other_instruments_clocks_running() {
    use crate::logical::{LogicalInstrumentIdentity, ProjectNamespace};
    let instrument =
        |id| LogicalInstrumentIdentity::new(ProjectNamespace::from_bytes([5; 16]), id).unwrap();
    let mut assignments = crate::time::VoiceAssignments::default();
    for offset in [2, 37] {
        assignments.mark_assignment(Some(instrument(1)), QuantumOffset::new(offset).unwrap());
    }
    for offset in [2, 37] {
        assert!(
            assignments
                .for_scope(Some(ExecutionScope::InstrumentVoice(instrument(1))))
                .contains(offset)
        );
        assert!(
            !assignments
                .for_scope(Some(ExecutionScope::InstrumentVoice(instrument(2))))
                .contains(offset)
        );
        assert!(
            !assignments
                .for_scope(Some(ExecutionScope::Voice))
                .contains(offset)
        );
    }
}

#[test]
fn a_steal_resets_the_taken_voices_modulator_and_leaves_the_others() {
    // ADR-0058 clause 4 reaches a modulator through the pre-pass's reset marks: after the
    // third note takes the first voice, that voice's LFO restarts its cycle while the second
    // voice's runs on, so the two phases differ. With two notes and no steal they agree,
    // which is the control that says the difference is the reset and not the instancing.
    let plan = stealing_voice_with_lfo(false);
    let q = Q as u64;
    let stolen = [
        note_on(&plan, 60, 0),
        note_on(&plan, 67, q),
        note_on(&plan, 72, 4 * q + 5),
        note_off(&plan, 60, 12 * q),
        note_off(&plan, 67, 12 * q),
        note_off(&plan, 72, 12 * q),
    ];
    let (renderer, releases) = render_through(&plan, &stolen, 16);
    assert_eq!(releases, 1, "the third note took a voice");
    let phases = lfo_phases(&renderer);
    assert_eq!(phases.len(), 2, "one LFO per voice");
    assert!(
        (phases[0] - phases[1]).abs() > 1e-6,
        "the taken voice's LFO restarted: {phases:?}"
    );

    let held = [
        note_on(&plan, 60, 0),
        note_on(&plan, 67, q),
        note_off(&plan, 60, 12 * q),
        note_off(&plan, 67, 12 * q),
    ];
    let (renderer, releases) = render_through(&plan, &held, 16);
    assert_eq!(releases, 0);
    let phases = lfo_phases(&renderer);
    assert!(
        (phases[0] - phases[1]).abs() < 1e-12,
        "without a steal both run on together: {phases:?}"
    );
}

#[test]
fn a_modulated_voice_plan_renders_the_same_bits_offline_and_through_the_scheduler() {
    // The two paths differ in who drives the blocks and where events enter; the pre-pass
    // is in both, and the offline render is the compiled stream's one priming quantum
    // apart — as `P06-S007` holds for an unmodulated voice.
    let plan = stealing_voice_with_lfo(false);
    let q = Q as u64;
    let events = [note_on(&plan, 60, 0), note_on(&plan, 67, q)];
    let quanta = 12;
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(&plan, &events).expect("the stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
    let mut through = Vec::new();
    let mut done = 0;
    while done < quanta * Q {
        let this = BLOCK.min(quanta * Q - done);
        let mut samples = vec![0.0_f32; this];
        let output =
            AudioBlockMut::new(&mut samples, this, ChannelLayout::Mono).expect("a shaped block");
        scheduler
            .render(&mut renderer, &mut arbiter, output)
            .expect("the stream renders");
        through.extend_from_slice(&samples);
        done += this;
    }
    let offline = render_offline(
        plan,
        FrameCount::new((quanta * Q) as u64),
        PlanPosition::ZERO,
        &events
            .iter()
            .map(|event| {
                crate::offline::OfflineEvent::new(
                    SampleTime::new(event.position().as_u64()),
                    event.payload(),
                )
            })
            .collect::<Vec<_>>(),
    )
    .expect("renders");
    let through_bits: Vec<u32> = through[Q..].iter().map(|s| s.to_bits()).collect();
    let offline_bits: Vec<u32> = offline[..(quanta - 1) * Q]
        .iter()
        .map(|s| s.to_bits())
        .collect();
    assert_eq!(through_bits, offline_bits);
    assert!(through.iter().any(|s| s.abs() > 0.1), "audible");
}

#[test]
fn an_audio_script_resets_at_the_taken_voices_exact_sample() {
    use crate::script::{ProjectSeed, ScriptIdentity, ScriptStateId};
    let program = ScriptIdentity::new(SOURCE, ScriptStateId::new(1), ProjectSeed::new(2))
        .compile_audio(
            "out = accum(0.125)",
            SampleRate::new(RATE).expect("rate"),
            ChannelLayout::Mono,
            &[],
        )
        .expect("program");
    let ir = GraphIr::builder()
        .script(program, ExecutionScope::Voice)
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(crate::ir::PlanDeclarations {
            note_producers: vec![crate::ir::NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(2),
            stealing: StealingPolicy::Oldest {
                fade: FrameCount::new(128),
            },
            ..crate::ir::PlanDeclarations::default()
        })
        .build()
        .expect("IR");
    let plan = admit(&ir);
    let q = Q as u64;
    let held = [note_on(&plan, 60, 0), note_on(&plan, 67, q)];
    let taken = [held[0], held[1], note_on(&plan, 72, 4 * q + 5)];
    let states = |events: &[PlanEvent]| {
        render_through(&plan, events, 8)
            .0
            .node_states()
            .iter()
            .filter_map(|state| {
                if let NodeState::Script {
                    registers, seed, ..
                } = state
                {
                    Some((*registers, *seed))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let code = perty_script::compile::compile(
        "out = accum(0.125)",
        &perty_script::compile::CompileOptions::default(),
    )
    .0
    .expect("oracle program")
    .script;
    for (events, evaluations) in [(&held[..], [448, 448]), (&taken[..], [59, 448])] {
        let states = states(events);
        assert_eq!(states.len(), 2);
        for ((actual, seed), count) in states.into_iter().zip(evaluations) {
            let mut expected = perty_script::RegisterFile::new(0, seed.as_u64());
            for _ in 0..count {
                let _ = code.eval(&[], &mut expected, &perty_script::EvalContext::audio(RATE));
            }
            assert_eq!(
                actual, expected,
                "the reset at 6Q+5 leaves 59 evaluations; the other voice keeps all 448"
            );
        }
    }
}

#[test]
fn seeded_sample_and_hold_holds_per_cycle_advances_on_wrap_and_resets_deterministically() {
    use crate::ir::LfoSeed;

    let make = |seed: u32| PreparedNode::Lfo {
        assignment_scope: None,
        retrigger_enabled: false,
        seconds_per_frame: 1.0 / f64::from(RATE),
        sample_rate: RATE,
        synced_cycles_per_frame: None,
        sync_division: None,
        waveform: LfoWaveform::SampleAndHold,
        polarity: LfoPolarity::Bipolar,
        phase_offset: 0.0,
        rate: Hertz::ONE,
        depth: NormalizedValue::FULL,
        seed: Some(LfoSeed::new(seed)),
    };

    let p1 = make(42);
    let mut s1 = NodeState::initial(&p1);
    let cycle1 = run(&p1, &mut s1, PERIOD_PER_QUANTUM, 1.0, &[]);
    let cycle2 = run(&p1, &mut s1, PERIOD_PER_QUANTUM, 1.0, &[]);
    assert!(cycle1.iter().all(|&v| v.to_bits() == cycle1[0].to_bits()));
    assert!(cycle2.iter().all(|&v| v.to_bits() == cycle2[0].to_bits()));
    assert!((-1.0..=1.0).contains(&cycle1[0]) && (-1.0..=1.0).contains(&cycle2[0]));
    assert_ne!(cycle1[0].to_bits(), cycle2[0].to_bits());

    let reset = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let after_reset = run(&p1, &mut s1, PERIOD_PER_QUANTUM, 1.0, &reset);
    assert_eq!(after_reset, cycle1);

    let mut s_zero = NodeState::initial(&p1);
    let hold1 = run(&p1, &mut s_zero, 0.0, 1.0, &[]);
    let hold2 = run(&p1, &mut s_zero, 0.0, 1.0, &[]);
    assert_eq!(hold1, cycle1);
    assert_eq!(hold2, cycle1);

    let p2 = make(99);
    let mut s2 = NodeState::initial(&p2);
    let other = run(&p2, &mut s2, PERIOD_PER_QUANTUM, 1.0, &[]);
    assert_ne!(other[0].to_bits(), cycle1[0].to_bits());
}

#[test]
fn seeded_smooth_random_is_c1_continuous_forward_and_backward_and_resets_deterministically() {
    use crate::ir::LfoSeed;

    let prepared = PreparedNode::Lfo {
        assignment_scope: None,
        retrigger_enabled: false,
        seconds_per_frame: 1.0 / f64::from(RATE),
        sample_rate: RATE,
        synced_cycles_per_frame: None,
        sync_division: None,
        waveform: LfoWaveform::SmoothRandom,
        polarity: LfoPolarity::Bipolar,
        phase_offset: 0.0,
        rate: Hertz::ONE,
        depth: NormalizedValue::FULL,
        seed: Some(LfoSeed::new(77)),
    };
    let mut state = NodeState::initial(&prepared);
    let c1 = run(&prepared, &mut state, PERIOD_PER_QUANTUM, 1.0, &[]);
    let c2 = run(&prepared, &mut state, PERIOD_PER_QUANTUM, 1.0, &[]);

    assert!(c1.iter().chain(c2.iter()).all(|v| (-1.0..=1.0).contains(v)));
    assert!((c1[Q - 1] - c1[0]).abs() > 0.05);
    assert!((c2[Q - 1] - c2[0]).abs() > 0.05);
    let boundary_step = (c2[0] - c1[Q - 1]).abs();
    assert!(
        boundary_step < 0.01,
        "SmoothRandom jumped across forward cycle boundary: {boundary_step}"
    );
    let reset = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let restarted = run(&prepared, &mut state, PERIOD_PER_QUANTUM, 1.0, &reset);
    assert_eq!(restarted, c1);

    // Reverse phase motion (negative rate) must also remain C1-continuous across wrap.
    let mut rev_state = NodeState::initial(&prepared);
    let r1 = run(&prepared, &mut rev_state, -PERIOD_PER_QUANTUM, 1.0, &[]);
    let r2 = run(&prepared, &mut rev_state, -PERIOD_PER_QUANTUM, 1.0, &[]);
    assert!(r1.iter().chain(r2.iter()).all(|v| (-1.0..=1.0).contains(v)));
    let max_rev_step = r1
        .iter()
        .chain(r2.iter())
        .copied()
        .collect::<Vec<_>>()
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_rev_step < 0.1,
        "SmoothRandom stepped discontinuously under negative rate: {max_rev_step}"
    );
    let rev_wrap_step = (r1[1] - r1[0]).abs();
    assert!(
        rev_wrap_step < 0.01,
        "SmoothRandom jumped on initial backward wrap: {rev_wrap_step}"
    );
}

#[test]
fn tempo_sync_locks_to_transport_when_playing_and_transitions_smoothly_to_held() {
    let sync_step = (120.0_f64 / 60.0) / 1.0 / f64::from(RATE);
    let prepared = PreparedNode::Lfo {
        assignment_scope: None,
        retrigger_enabled: false,
        seconds_per_frame: 1.0 / f64::from(RATE),
        sample_rate: RATE,
        synced_cycles_per_frame: Some(sync_step),
        sync_division: Some(1.0),
        waveform: LfoWaveform::Sawtooth,
        polarity: LfoPolarity::Bipolar,
        phase_offset: 0.0,
        rate: Hertz::new(99.0).expect("ignored under tempo_sync"),
        depth: NormalizedValue::FULL,
        seed: None,
    };

    let mut state = NodeState::initial(&prepared);
    let mut out = vec![0.0_f32; Q];
    let mut ramps = vec![99.0_f32; Q];
    ramps.extend(std::iter::repeat_n(1.0_f32, Q));
    let mut io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out,
        channels: ChannelLayout::Mono,
        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
        timeline: crate::time::QuantumTimeline::linear(Some(PlanPosition::new(12_000))),
        controls: &[],
        ramps: &ramps,
        samples: &[],
        scripts: crate::script::ScriptResources::default(),
        history: &mut [],
    };
    lfo(&prepared, &mut state, &mut io);
    assert!(
        out[0].abs() < 1e-6,
        "beat-locked sawtooth at beat 0.5 should start at 0.0, got {}",
        out[0]
    );
    let expected_last = (2.0 * (0.5 + 63.0 * sync_step) - 1.0) as f32;
    assert!((out[Q - 1] - expected_last).abs() < 1e-6);

    // Transitioning directly from playing to held must advance on frame 0 without
    // repeating the last locked sample.
    let mut transition_out = vec![0.0_f32; Q];
    let mut transition_io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut transition_out,
        channels: ChannelLayout::Mono,
        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
        timeline: crate::time::QuantumTimeline::held(Some(PlanPosition::new(12_064))),
        controls: &[],
        ramps: &ramps,
        samples: &[],
        scripts: crate::script::ScriptResources::default(),
        history: &mut [],
    };
    lfo(&prepared, &mut state, &mut transition_io);
    let expected_next = (2.0 * (0.5 + 64.0 * sync_step) - 1.0) as f32;
    assert!(
        (transition_out[0] - expected_next).abs() < 1e-6,
        "playing->held must advance cleanly to frame 64 ({expected_next}), got {}",
        transition_out[0]
    );
    assert_ne!(transition_out[0].to_bits(), out[Q - 1].to_bits());

    // Fresh held (stopped) timeline accumulates from phase 0 at sync_step.
    let mut held_state = NodeState::initial(&prepared);
    let mut held_out = vec![0.0_f32; Q];
    let mut held_io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut held_out,
        channels: ChannelLayout::Mono,
        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
        timeline: crate::time::QuantumTimeline::held(Some(PlanPosition::new(12_000))),
        controls: &[],
        ramps: &ramps,
        samples: &[],
        scripts: crate::script::ScriptResources::default(),
        history: &mut [],
    };
    lfo(&prepared, &mut held_state, &mut held_io);
    assert!((held_out[0] - (-1.0)).abs() < 1e-6);
    let expected_held_last = (2.0 * (63.0 * sync_step) - 1.0) as f32;
    assert!((held_out[Q - 1] - expected_held_last).abs() < 1e-6);
}

#[test]
fn voice_instance_decorrelation_gives_distinct_deterministic_random_lfo_streams() {
    use crate::ir::LfoSeed;
    use crate::plan::VoiceInstanceIndex;

    let prepared = PreparedNode::Lfo {
        assignment_scope: None,
        retrigger_enabled: false,
        seconds_per_frame: 1.0 / f64::from(RATE),
        sample_rate: RATE,
        synced_cycles_per_frame: None,
        sync_division: None,
        waveform: LfoWaveform::SampleAndHold,
        polarity: LfoPolarity::Bipolar,
        phase_offset: 0.0,
        rate: Hertz::ONE,
        depth: NormalizedValue::FULL,
        seed: Some(LfoSeed::new(1234)),
    };
    let mut v0 = NodeState::initial(&prepared);
    let mut v1 = NodeState::initial(&prepared);
    v0.initialize_noise_instance(&prepared, VoiceInstanceIndex::measured(0));
    v1.initialize_noise_instance(&prepared, VoiceInstanceIndex::measured(1));
    let out0 = run(&prepared, &mut v0, PERIOD_PER_QUANTUM, 1.0, &[]);
    let out1 = run(&prepared, &mut v1, PERIOD_PER_QUANTUM, 1.0, &[]);
    assert_ne!(out0[0].to_bits(), out1[0].to_bits());

    let reset = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let out1_reset = run(&prepared, &mut v1, PERIOD_PER_QUANTUM, 1.0, &reset);
    assert_eq!(out1_reset, out1);
}

#[test]
fn unrepresentable_lfo_sync_rate_fails_preparation_with_dedicated_fault() {
    use crate::diagnostics::{CompileError, PreparationFault};
    use crate::ir::LfoTempoSync;
    use crate::quantities::BeatDivision;
    use crate::tempo::Bpm;

    let ir = GraphIr::builder()
        .node(
            LFO,
            IrNodeKind::Lfo {
                restart_on_assignment: false,
                waveform: LfoWaveform::Sine,
                rate: Hertz::ONE,
                depth: NormalizedValue::FULL,
                phase_offset: PhaseOffset::ZERO,
                polarity: LfoPolarity::Bipolar,
                tempo_sync: Some(LfoTempoSync::new(
                    Bpm::new(f64::MAX).expect("valid large bpm"),
                    BeatDivision::new(f32::MIN_POSITIVE).expect("valid tiny division"),
                )),
                seed: None,
            },
            ExecutionScope::Global,
        )
        .node(
            CONSTANT,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (CONSTANT, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (LFO, PortId::FIRST),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("graph");
    let err = compile(&ir, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap_err();
    assert!(
        matches!(
            err,
            CompileError::NodeNotPreparable {
                node,
                fault: PreparationFault::LfoSyncRateUnrepresentable { .. }
            } if node == LFO
        ),
        "expected LfoSyncRateUnrepresentable, got {err:?}"
    );
}

#[test]
fn steal_resets_the_free_running_lfo_at_the_same_base_frame_at_every_rate() {
    use crate::oversampling::InstrumentRate;
    for rate in [
        InstrumentRate::Base,
        InstrumentRate::Double,
        InstrumentRate::Quadruple,
    ] {
        let plan = voice_at_rate(
            lfo_builder(false, ExecutionScope::Voice),
            StealingPolicy::Oldest {
                fade: FrameCount::new(128),
            },
            rate,
        );
        let events = [
            note_on(&plan, 60, 0),
            note_on(&plan, 67, 319),
            note_on(&plan, 72, 530),
        ];
        let control = lfo_phases(&render_through(&plan, &events[..2], 16).0);
        let actual = lfo_phases(&render_through(&plan, &events, 16).0);
        let reset_frame = (control[0] - actual[0]) * f64::from(RATE) / 2.0;
        assert!(
            (reset_frame - 658.0).abs() < 0.0001,
            "{rate:?}: {reset_frame}"
        );
    }
}
