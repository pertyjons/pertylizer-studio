//! `SOUND-INV-027` — the modulation edge and the first native modulator, `P07-S001`.
//!
//! An LFO feeds a declared parameter through a modulation edge whose depth is in the
//! target law's units; the renderer evaluates the source in a pre-pass, composes the sum
//! into the parameter's slot before the quantum's positioned writes are placed, and the
//! kernel reads one resolved value. Nothing here reads a kernel's state: every claim is
//! held on rendered samples, by bits.
//!
//! # The oracle
//!
//! The slot's arithmetic is already held by `parameter_slot`; what this file holds is that
//! the **edge** delivers exactly that arithmetic at exactly the quantum's first frame. The
//! oracle is therefore two renders of plans without an edge: the LFO's own per-frame values,
//! read by patching it into an amplifier's control port over a constant of one; and the
//! target sine driven by a positioned `SetParameter` at every quantum boundary carrying the
//! value the slot composes from that frame — `base × 2^(depth × v / 12)` in the same `f32`
//! steps. A modulated render that is not those bits has moved the composition, the frame,
//! or the value.

#[path = "../common/mod.rs"]
mod common;

use common::{OUTPUT, SOURCE, profile};
use perty_engine::diagnostics::CompileError;
use perty_engine::ir::{
    ExecutionScope, GraphIr, IrError, IrNodeKind, LfoPolarity, LfoWaveform, ModulationDepth,
    ModulationUnit, NodeId, PortId, SignalDomain, parameters,
};
use perty_engine::node::AMPLIFIER_CONTROL;
use perty_engine::offline::{OfflineEvent, render_offline};
use perty_engine::plan::{CompiledPlan, PlanOp};
use perty_engine::quantities::{
    Amplitude, ChannelLayout, Hertz, NormalizedValue, ParameterValue, PhaseOffset, Seconds,
};
use perty_engine::render::{AudioBlockMut, Renderer, TimedEvents};
use perty_engine::report::{ResourceAmount, ResourceField};
use perty_engine::schedule::CompiledPayload;
use perty_engine::stream::StreamControl;
use perty_engine::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};

mod automated_fields;
mod envelopes;
mod filters;
mod fixtures;
use fixtures::*;
mod levels;
mod lfo_inputs;
mod sources;

const LFO: NodeId = NodeId::new(10);
const SECOND_LFO: NodeId = NodeId::new(11);
const CONSTANT: NodeId = NodeId::new(20);
const AMPLIFIER: NodeId = NodeId::new(21);
const ENVELOPE: NodeId = NodeId::new(30);
const Q: u64 = QUANTUM_FRAMES as u64;
const QUANTA: u64 = 64;
const FRAMES: u64 = QUANTA * Q;
const BASE: f32 = 440.0;
const PEAK: f32 = 0.5;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

#[test]
fn an_lfo_on_the_frequency_is_the_sine_driven_by_the_composed_value_at_each_boundary() {
    // Vibrato at seven semitones from a five-hertz sine: the modulated render is, bit for
    // bit, the sine alone written at every quantum boundary with the value the slot
    // composes from the LFO's first frame of that quantum.
    let modulator = lfo(LfoWaveform::Sine, 5.0);
    let plan = admit(&modulated(
        ExecutionScope::Global,
        &[(LFO, modulator)],
        &[(LFO, parameters::SINE_FREQUENCY, semitones(7.0))],
    ));
    let wave = read_lfo(modulator);
    let vibrato = render(&plan, &[]);
    let driven = driven_sine(|q| composed_frequency(BASE, 7.0 * wave[(q * Q) as usize]));
    assert_eq!(
        bits(&vibrato),
        bits(&driven),
        "the edge delivered another value or frame"
    );

    // The falsifier: the same plan renders the plain sine only where the depth is zero.
    let plain = render(&admit(&common::source_plan(sine())), &[]);
    assert_ne!(
        bits(&vibrato),
        bits(&plain),
        "seven semitones changed nothing"
    );
    let still = admit(&modulated(
        ExecutionScope::Global,
        &[(LFO, modulator)],
        &[(LFO, parameters::SINE_FREQUENCY, semitones(0.0))],
    ));
    assert_eq!(
        bits(&render(&still, &[])),
        bits(&plain),
        "a zero-depth edge is not silence for the base"
    );
}

#[test]
fn a_modulated_render_is_the_same_bits_under_every_host_partition() {
    // The exit gate's cadence shape for a native modulator: a time-varying source, four
    // partitions, one set of bits. A pre-pass that ran per call rather than per quantum, or
    // a composition that read the LFO from the previous call's buffer, fails here.
    let plan = admit(&modulated(
        ExecutionScope::Global,
        &[(LFO, lfo(LfoWaveform::Triangle, 3.0))],
        &[(LFO, parameters::SINE_FREQUENCY, semitones(5.0))],
    ));
    let total = FRAMES as usize;
    let whole = [total];
    let blocks_256 = [256; 16];
    let blocks_64 = [64; 64];
    let irregular = [17, 511, 3, 64, 1024, 1, 100, 2376];
    let reference = render_partitioned(&plan, &whole);
    assert!(
        reference.iter().any(|sample| sample.abs() > 0.1),
        "the render is audible"
    );
    for partition in [&blocks_256[..], &blocks_64[..], &irregular[..]] {
        assert_eq!(
            bits(&render_partitioned(&plan, partition)),
            bits(&reference),
            "partition {partition:?} rendered other bits"
        );
    }
}

#[test]
fn two_edges_into_one_parameter_sum_in_the_laws_units() {
    // Two LFOs at different rates on one frequency: the sum is gathered edge by edge in
    // identity order, and the oracle takes the same two steps.
    let first = lfo(LfoWaveform::Sine, 5.0);
    let second = lfo(LfoWaveform::Sawtooth, 2.0);
    let plan = admit(&modulated(
        ExecutionScope::Global,
        &[(LFO, first), (SECOND_LFO, second)],
        &[
            (LFO, parameters::SINE_FREQUENCY, semitones(7.0)),
            (SECOND_LFO, parameters::SINE_FREQUENCY, semitones(-3.0)),
        ],
    ));
    let (wave_a, wave_b) = (read_lfo(first), read_lfo(second));
    let both = render(&plan, &[]);
    let driven = driven_sine(|q| {
        let frame = (q * Q) as usize;
        let gathered = (0.0_f32 + 7.0 * wave_a[frame]) + (-3.0 * wave_b[frame]);
        composed_frequency(BASE, gathered)
    });
    assert_eq!(bits(&both), bits(&driven));
}

#[test]
fn an_override_written_under_an_edge_keeps_the_modulation_in_force() {
    // A positioned frequency write to 880 Hz at quantum twenty: from there the vibrato is
    // around 880, not around 440 and not 880 flat. At the write's own quantum both the
    // pre-pass's value and the write land at the first frame, in that order, so the write
    // — composed with the same sum — is what the kernel keeps.
    let modulator = lfo(LfoWaveform::Sine, 5.0);
    let plan = admit(&modulated(
        ExecutionScope::Global,
        &[(LFO, modulator)],
        &[(LFO, parameters::SINE_FREQUENCY, semitones(7.0))],
    ));
    let frequency = plan
        .resolve_parameter(SOURCE, parameters::SINE_FREQUENCY)
        .expect("the sine declares a frequency");
    let wave = read_lfo(modulator);
    let written = render(
        &plan,
        &[OfflineEvent::new(
            SampleTime::new(20 * Q),
            CompiledPayload::SetParameter {
                slot: frequency,
                value: ParameterValue::new(880.0).expect("finite"),
            },
        )],
    );
    let driven = driven_sine(|q| {
        let base = if q < 20 { BASE } else { 880.0 };
        composed_frequency(base, 7.0 * wave[(q * Q) as usize])
    });
    assert_eq!(bits(&written), bits(&driven));
}

#[test]
fn an_edge_into_a_quantum_rate_parameter_retargets_its_segment_at_the_boundary() {
    // The amplitude is quantum-rate and decibel-additive. Its oracle is the sine alone with
    // a quantum-rate write at every boundary carrying `peak × 10^(6 × v / 20)`, applied at
    // the boundary as `apply` applies it — so the segment the kernel reads per frame is the
    // same buffer under both.
    let modulator = lfo(LfoWaveform::Sine, 4.0);
    let plan = admit(&modulated(
        ExecutionScope::Global,
        &[(LFO, modulator)],
        &[(
            LFO,
            parameters::SINE_AMPLITUDE,
            depth(ModulationUnit::Decibels, 6.0),
        )],
    ));
    let wave = read_lfo(modulator);
    let tremolo = render(&plan, &[]);

    let alone = admit(&common::source_plan(sine()));
    let amplitude = alone
        .resolve_parameter(SOURCE, parameters::SINE_AMPLITUDE)
        .expect("the sine declares an amplitude");
    let events: Vec<OfflineEvent> = (0..QUANTA)
        .map(|q| {
            let modulation = 6.0 * wave[(q * Q) as usize];
            OfflineEvent::new(
                SampleTime::new(q * Q),
                CompiledPayload::SetParameter {
                    slot: amplitude,
                    value: ParameterValue::new(PEAK * 10.0_f32.powf(modulation / 20.0))
                        .expect("finite"),
                },
            )
        })
        .collect();
    assert_eq!(bits(&tremolo), bits(&render(&alone, &events)));
    assert_ne!(
        bits(&tremolo),
        bits(&render(&alone, &[])),
        "six decibels changed nothing"
    );
}

#[test]
fn a_plan_without_an_edge_has_no_pre_pass() {
    let plan = admit(&common::source_plan(sine()));
    assert_eq!(plan.prepass_ops(), 0);
    assert!(
        plan.ops()
            .iter()
            .all(|op| !matches!(op, PlanOp::Modulate(_)))
    );
}

#[test]
fn the_charges_derive_alike_from_the_ir_and_the_plan_and_cover_what_is_held() {
    // A sample-positioned target in the voice scope receives one control per instance per
    // quantum, and the scratch is charged for it; a quantum-rate target receives none.
    for voices in [1_u32, 2, 8] {
        let ir = GraphIr::builder()
            .node(SOURCE, sine(), ExecutionScope::Voice)
            .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Voice)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .modulate(
                (LFO, PortId::FIRST),
                (SOURCE, parameters::SINE_FREQUENCY),
                semitones(7.0),
            )
            .modulate(
                (LFO, PortId::FIRST),
                (SOURCE, parameters::SINE_AMPLITUDE),
                depth(ModulationUnit::Decibels, 3.0),
            )
            .declaring(common::compiled_notes(voices))
            .build()
            .expect("a readable plan");
        let host = profile(FRAMES, ChannelLayout::Mono);
        let plan = common::admit(&ir, host);
        assert_eq!(ir.modulated_sample_positioned_rows(), voices);
        assert_eq!(
            plan.modulated_sample_positioned_rows(),
            ir.modulated_sample_positioned_rows()
        );
        let (_control, renderer) = StreamControl::open(plan, ORIGIN).expect("the stream opens");
        let charged = perty_engine::render::timed_control_scratch_bytes(
            host.limits().events().max_events_per_quantum(),
            renderer.prepared_record_count(),
            perty_engine::quantities::HeldNoteCount::measured(voices),
            perty_engine::render::release_group_writes(ir.max_writes_per_note())
                .fanned_out(ir.sample_positioned_fan_out())
                .widest(ir.steal_expansion()),
            ir.max_writes_per_note(),
            ir.modulated_sample_positioned_rows(),
            ir.voice_instances(),
        );
        let held = renderer.control_scratch_bytes();
        assert!(
            charged >= held as u64,
            "{voices} voices: charged {charged} bytes of control scratch, holds {held}"
        );
    }
}

#[test]
fn edges_into_a_voice_parameter_are_admitted_as_slots_per_voice() {
    // Two edges into voice-scope targets request two slots; an edge into a global target
    // requests none of this row.
    let ir = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Voice)
        .node(LFO, lfo(LfoWaveform::Sine, 5.0), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(7.0),
        )
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_AMPLITUDE),
            depth(ModulationUnit::Decibels, 3.0),
        )
        .build()
        .expect("a readable plan");
    let outcome = perty_engine::compile::compile(
        &ir,
        &perty_engine::compile::RenderConfig::new(profile(FRAMES, ChannelLayout::Mono)),
    );
    let row = outcome
        .report()
        .row(ResourceField::ModMatrixSlotsPerVoice)
        .expect("the row is reported");
    assert_eq!(
        row.requested(),
        ResourceAmount::Slots(perty_engine::quantities::SlotCount::measured(2))
    );
    assert_eq!(
        row.contributor(),
        perty_engine::ir::IrObject::Node(SOURCE),
        "attributed to the target node"
    );
    let outcome = perty_engine::compile::compile(
        &modulated(
            ExecutionScope::Global,
            &[(LFO, lfo(LfoWaveform::Sine, 5.0))],
            &[(LFO, parameters::SINE_FREQUENCY, semitones(7.0))],
        ),
        &perty_engine::compile::RenderConfig::new(profile(FRAMES, ChannelLayout::Mono)),
    );
    let row = outcome
        .report()
        .row(ResourceField::ModMatrixSlotsPerVoice)
        .expect("the row is reported");
    assert_eq!(
        row.requested(),
        ResourceAmount::Slots(perty_engine::quantities::SlotCount::measured(0))
    );
}

// --- refusals, each by name ---------------------------------------------------------------

#[test]
fn a_depth_in_another_unit_than_the_targets_law_is_refused() {
    let error = refuse(&modulated(
        ExecutionScope::Global,
        &[(LFO, lfo(LfoWaveform::Sine, 5.0))],
        &[(
            LFO,
            parameters::SINE_FREQUENCY,
            depth(ModulationUnit::Decibels, 6.0),
        )],
    ));
    assert!(
        matches!(
            error,
            CompileError::ModulationUnitMismatch {
                node,
                declared: ModulationUnit::Decibels,
                expected: ModulationUnit::Semitones,
                ..
            } if node == SOURCE
        ),
        "{error:?}"
    );
}

#[test]
fn a_random_shape_is_refused_until_a_seed_exists() {
    // `P06-R001`: a random LFO shape without an explicit `LfoSeed` fails closed at
    // validation whether or not a modulation edge reads the node.
    for waveform in [LfoWaveform::SampleAndHold, LfoWaveform::SmoothRandom] {
        let error = refuse(&modulated(
            ExecutionScope::Global,
            &[(LFO, lfo(waveform, 5.0))],
            &[],
        ));
        assert!(
            matches!(error, CompileError::SeedlessRandomWaveform { node, waveform: named } if node == LFO && named == waveform),
            "{error:?}"
        );
    }
}

#[test]
fn an_edge_naming_a_node_the_plan_lacks_or_leaving_the_output_cannot_be_built() {
    let dangling = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .modulate(
            (LFO, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .build();
    assert!(
        matches!(dangling, Err(IrError::UnknownModulationNode { node, .. }) if node == LFO),
        "{dangling:?}"
    );
    let from_output = GraphIr::builder()
        .node(SOURCE, sine(), ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .modulate(
            (OUTPUT, PortId::FIRST),
            (SOURCE, parameters::SINE_FREQUENCY),
            semitones(1.0),
        )
        .build();
    assert!(
        matches!(from_output, Err(IrError::ModulationNotFromASource { node, .. }) if node == OUTPUT),
        "{from_output:?}"
    );
}

#[test]
fn the_lfo_is_discoverable_with_its_two_quantum_rate_controls() {
    use perty_engine::node::{NodeKindId, catalog};
    let entry = catalog()
        .into_iter()
        .find(|entry| entry.id == NodeKindId::Lfo)
        .expect("the LFO is discoverable");
    assert_eq!(entry.name, "lfo");
    assert_eq!(entry.parameters.len(), 2);
    assert!(
        entry
            .parameters
            .iter()
            .all(|parameter| parameter.rate == perty_engine::plan::ControlRate::Quantum)
    );
    assert!(!entry.playable);
    assert_eq!(entry.ports.len(), 3);
    assert!(
        entry
            .ports
            .iter()
            .all(|port| port.domain == SignalDomain::Control)
    );
}

// --- `P07-S002a`: the filter's and the envelope's controls ---------------------------------

const FILTER: NodeId = NodeId::new(40);
const CUTOFF: f32 = 1_000.0;
