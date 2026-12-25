//! `P06-S001`: `N` voice instances of one prepared voice plan.
//!
//! Inside the crate to read the renderer's state table and the plan's prepared records
//! directly: the falsifiers are that two overlapping notes render as two voices, that a
//! release ends its own voice and no other, that the prepared data is shared and the state
//! is not, and that the report charges exactly what preparation holds per instance.

use crate::compile::{RenderConfig, compile};
#[cfg(feature = "simulated-ingress")]
use crate::identity::ProducerId;
use crate::identity::{
    CompiledRangeMinter, IdentityTable, LiveRangeMinter, OrphanCause, Resolution,
};
#[cfg(feature = "simulated-ingress")]
use crate::ingress::{ExhaustedResource, IngressRefused, PerformanceIngress};
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain, StealingPolicy,
};
use crate::plan::{CompiledPlan, PlanOp};
use crate::profile::HostProfile;
use crate::publish::PublicationArbiter;
use crate::quantities::{
    Amplitude, Cents, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
    SampleRate, Seconds, Velocity,
};
use crate::render::{AudioBlockMut, PreparedRenderer};
use crate::report::{ResourceAmount, ResourceField};
use crate::schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent};
use crate::stream::StreamControl;
use crate::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor};

mod admission;
mod bends;
use bends::*;
mod composition;
use composition::*;
mod latency;
mod stealing;

const OSCILLATOR: NodeId = NodeId::new(1);
const ENVELOPE: NodeId = NodeId::new(2);
const AMPLIFIER: NodeId = NodeId::new(3);
const OUTPUT: NodeId = NodeId::new(4);
const Q: u64 = QUANTUM_FRAMES as u64;
const BLOCK: usize = 256;
const ORIGIN: StreamAnchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);

#[test]
fn two_overlapping_notes_render_as_the_sum_of_two_single_note_renders() {
    // The core claim, sample for sample. Each note alone sounds on one instance while the
    // others hold exact zeros; together they sound on two. The kernels are deterministic and
    // every instance starts from the same prepared record, so the second note renders the
    // same bytes whichever instance it lands on, and the voice sum adds them in one order.
    let plan = admit(&voice(4));
    let a = note(&plan, 60, 0, 12 * Q);
    let b = note(&plan, 67, 3 * Q + 5, 12 * Q);
    let alone_a = render(&plan, std::slice::from_ref(&a), 16);
    let alone_b = render(&plan, std::slice::from_ref(&b), 16);
    let together = render(&plan, &[a, b], 16);
    assert!(alone_a.iter().any(|s| *s != 0.0) && alone_b.iter().any(|s| *s != 0.0));
    let summed: Vec<f32> = alone_a.iter().zip(&alone_b).map(|(x, y)| x + y).collect();
    assert_eq!(together, summed, "two notes did not render as two voices");
    // And they are two: the overlap is louder than either alone at some sample.
    let peak = |s: &[f32]| s.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
    assert!(peak(&together) > peak(&alone_a).max(peak(&alone_b)) * 1.05);
}

#[test]
fn a_release_ends_its_own_voice_and_no_other() {
    // Note A holds throughout; note B starts later and ends before A does. After B's release
    // the render equals A alone, bit for bit — B's instance is silent and A's untouched — and
    // during B, it does not.
    let plan = admit(&voice(4));
    let a = note(&plan, 60, 0, 30 * Q);
    let b = note(&plan, 72, 4 * Q, 8 * Q);
    let alone_a = render(&plan, std::slice::from_ref(&a), 24);
    let both = render(&plan, &[a, b], 24);
    // Output lags engine time by the primed quantum: B is released at engine 12Q, output 13Q.
    let after = (13 * Q) as usize;
    assert_eq!(
        &both[after..],
        &alone_a[after..],
        "after B's release the render is not A alone"
    );
    let during = (5 * Q) as usize..(12 * Q) as usize;
    assert_ne!(&both[during.clone()], &alone_a[during], "B did not sound");
}

#[test]
fn a_release_of_a_key_ends_the_newest_open_note_on_that_key() {
    // Two notes on one key, the second struck softer. The one release names the key, and
    // it ends the **newest** — `CompiledPayload::NoteOff`'s rule — so what remains is the
    // first note, bit for bit. Ending the oldest instead would leave the softer note, which
    // the comparison sees because velocity scales the envelope.
    let plan = admit(&voice(4));
    let loud = note(&plan, 60, 0, 30 * Q);
    let soft = struck(&plan, 60, Velocity::saturating(0.5), 4 * Q, 8 * Q);
    let alone = render(&plan, std::slice::from_ref(&loud), 24);
    let both = render(&plan, &[loud, soft], 24);
    let after = (13 * Q) as usize;
    assert_eq!(
        &both[after..],
        &alone[after..],
        "the release did not end the newest note on the key"
    );
    let during = (5 * Q) as usize..(12 * Q) as usize;
    assert_ne!(
        &both[during.clone()],
        &alone[during],
        "the soft note did not sound"
    );
}

#[test]
fn a_parameter_write_to_a_voice_scope_control_reaches_every_instance() {
    // A compiled parameter write addresses the control, not an instance, so it fans out
    // over the group: opening the gate on a four-voice plan opens four envelopes, and the
    // voice sum carries four times what the same write renders on a one-voice plan. Only
    // a note's own magnitudes are per instance.
    let one = admit(&voice(1));
    let four = admit(&voice(4));
    let opened = |plan: &CompiledPlan| {
        let slot = plan
            .resolve_parameter(ENVELOPE, crate::ir::parameters::ENVELOPE_GATE)
            .expect("the gate is addressable");
        vec![PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::SetParameter {
                slot,
                value: crate::quantities::ParameterValue::ONE,
            },
        )]
    };
    let single = render(&one, &[opened(&one)], 8);
    let summed = render(&four, &[opened(&four)], 8);
    assert!(
        single.iter().any(|s| *s != 0.0),
        "the gate write did not sound"
    );
    assert_eq!(single.len(), summed.len());
    for (frame, (x, y)) in single.iter().zip(&summed).enumerate() {
        // Four identical instances added in one order: equal to `4x` up to the rounding of
        // three float additions.
        assert!(
            (4.0 * x - y).abs() <= 1e-6,
            "frame {frame}: four instances rendered {y}, one rendered {x}"
        );
    }
}

#[test]
fn a_quantum_rate_write_to_a_voice_scope_control_reaches_every_instance() {
    // The same fan-out on the quantum-rate path: the sine's amplitude is a smoothed,
    // quantum-rate control, and doubling it on a four-voice plan doubles every instance,
    // so the sum is four times the one-voice render of the same two writes. A write that
    // reached instance 0 alone would leave three instances at the prepared amplitude.
    let one = admit(&voice(1));
    let four = admit(&voice(4));
    let writes = |plan: &CompiledPlan| {
        let gate = plan
            .resolve_parameter(ENVELOPE, crate::ir::parameters::ENVELOPE_GATE)
            .expect("the gate is addressable");
        let amplitude = plan
            .resolve_parameter(OSCILLATOR, crate::ir::parameters::SINE_AMPLITUDE)
            .expect("the amplitude is addressable");
        vec![
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::SetParameter {
                    slot: gate,
                    value: crate::quantities::ParameterValue::ONE,
                },
            ),
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::SetParameter {
                    slot: amplitude,
                    value: crate::quantities::ParameterValue::new(0.5).expect("finite"),
                },
            ),
        ]
    };
    let single = render(&one, &[writes(&one)], 8);
    let summed = render(&four, &[writes(&four)], 8);
    let peak = |s: &[f32]| s.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
    assert!(
        peak(&single) > 0.4,
        "the amplitude write did not take: {}",
        peak(&single)
    );
    for (frame, (x, y)) in single.iter().zip(&summed).enumerate() {
        assert!(
            (4.0 * x - y).abs() <= 1e-6,
            "frame {frame}: four instances rendered {y}, one rendered {x}"
        );
    }
}

#[test]
fn a_quantum_full_of_fanned_out_writes_has_room_in_the_control_scratch() {
    // The scratch a quantum's sample-positioned controls land in is sized on the widest
    // write one event can make, and since `P06-S001` that is a parameter write fanned out
    // over the voice instances — sixteen here, wider than a note-on's three. Fill one
    // quantum with the compiled share's worth of gate writes: every instance's run has to
    // fit, or the runs past the end are dropped without a word and those instances stay
    // shut. Sixteen instances then render sixteen times what one does.
    let one = admit(&voice(1));
    let sixteen = admit(&voice(16));
    let share = profile()
        .limits()
        .events()
        .shares()
        .compiled_event_share()
        .get() as u64;
    assert!(
        share * 16 > 256 * 3 + 16,
        "the fixture must need more scratch than a note-on's expansion alone would size"
    );
    let writes = |plan: &CompiledPlan| {
        let gate = plan
            .resolve_parameter(ENVELOPE, crate::ir::parameters::ENVELOPE_GATE)
            .expect("the gate is addressable");
        (0..share)
            .map(|n| {
                PlanEvent::new(
                    PlanPosition::new(n % Q),
                    CompiledPayload::SetParameter {
                        slot: gate,
                        value: crate::quantities::ParameterValue::ONE,
                    },
                )
            })
            .collect::<Vec<_>>()
    };
    let single = render(&one, &[writes(&one)], 4);
    let summed = render(&sixteen, &[writes(&sixteen)], 4);
    assert!(
        single.iter().any(|s| *s != 0.0),
        "the gate writes did not sound"
    );
    for (frame, (x, y)) in single.iter().zip(&summed).enumerate() {
        assert!(
            (16.0 * x - y).abs() <= 1e-5,
            "frame {frame}: sixteen instances rendered {y}, one rendered {x}"
        );
    }
}

#[test]
fn a_new_occurrence_on_a_voice_starts_unbent() {
    // Per-note expression is the occurrence's: A is bent and released, and the next note on
    // the same voice starts at exactly the frequency its own key resolves to, read from the
    // oscillator's state. A bend that outlived its note would carry into C.
    use crate::node::kernels::SINE_FREQUENCY;
    let plan = admit(&voice(1));
    let p = 4 * Q + 5;
    let mut events: Vec<PlanEvent> = [
        note(&plan, 60, 0, 8 * Q),
        vec![bend(&plan, 60, p, 700.0)],
        note(&plan, 72, 10 * Q, 30 * Q),
    ]
    .iter()
    .flatten()
    .copied()
    .collect();
    events.sort_by_key(|event| event.position());
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(&plan, &events).expect("the stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
    let _ = drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        (12 * Q) as usize,
    );
    let tuning = crate::tuning::PreparedTuning::equal_temperament().expect("prepares");
    let expected = crate::quantities::ParameterValue::from_frequency(
        tuning.frequency_of(MidiNote::new(72).expect("a keyboard position")),
    );
    let frequencies: Vec<_> = renderer
        .node_states()
        .iter()
        .filter(|state| matches!(state, crate::node::kernels::NodeState::Sine { .. }))
        .filter_map(|state| state.control_value(SINE_FREQUENCY))
        .collect();
    assert_eq!(frequencies, vec![expected], "C carried A's bend");
}

#[test]
fn the_envelope_scales_its_level_by_v1s_sensitivity_law() {
    // ADR-0059 clause 2: the envelope's scale is V1's `1 − s × (1 − v)`, computed in the
    // kernel from the note's velocity and the authored sensitivity. With attack zero and
    // sustain full the envelope emits exactly that scale, and the amplifier multiplies the
    // full-velocity render by it, so the oracle is the same `f32` expression. Sensitivity
    // one is the bare velocity, zero ignores it.
    let reference = admit(&voice_composed(
        1,
        StealingPolicy::None,
        Seconds::ZERO,
        NormalizedValue::FULL,
        None,
    ));
    let full = render(&reference, &[note(&reference, 60, 0, 30 * Q)], 8);
    for (s, v) in [
        (1.0_f32, 0.25_f32),
        (0.0, 0.25),
        (0.5, 0.25),
        (0.75, 0.7559055),
    ] {
        let plan = admit(&voice_composed(
            1,
            StealingPolicy::None,
            Seconds::ZERO,
            NormalizedValue::new(s).expect("in range"),
            None,
        ));
        let rendered = render(
            &plan,
            &[struck(&plan, 60, Velocity::saturating(v), 0, 30 * Q)],
            8,
        );
        let scale = 1.0 - s * (1.0 - v);
        for (k, actual) in rendered.iter().copied().enumerate() {
            assert_eq!(actual, full[k] * scale, "s {s} v {v} frame {k}");
        }
    }
}

#[test]
fn a_velocity_scaler_applies_v1s_output_law_after_the_envelope() {
    // ADR-0059 clauses 3 and 4: with a scaler after the amplifier the note is scaled twice —
    // the envelope's `1 − s_env × (1 − v)` and then the scaler's `(1 − s_out) + s_out × v` —
    // and at both defaults that is V1's `velocity²`. The oracle applies the two `f32` factors
    // to the full-velocity render in the order the graph applies them. A scaler declares a
    // second velocity destination, so the note's expansion is three writes.
    let reference = admit(&voice_composed(
        1,
        StealingPolicy::None,
        Seconds::ZERO,
        NormalizedValue::FULL,
        None,
    ));
    let full = render(&reference, &[note(&reference, 60, 0, 30 * Q)], 8);
    let plan = admit(&voice_composed(
        1,
        StealingPolicy::None,
        Seconds::ZERO,
        NormalizedValue::FULL,
        Some(NormalizedValue::FULL),
    ));
    let slot = plan.resolve_note(ENVELOPE).expect("playable");
    assert_eq!(
        plan.note_magnitudes_of(slot).len(),
        3,
        "a pitch and two velocity destinations"
    );
    for v in [0.25_f32, 0.5, 0.7559055] {
        let rendered = render(
            &plan,
            &[struck(&plan, 60, Velocity::saturating(v), 0, 30 * Q)],
            8,
        );
        let envelope_scale = 1.0 - 1.0 * (1.0 - v);
        let output_scale = (1.0 - 1.0) + 1.0 * v;
        for (k, actual) in rendered.iter().copied().enumerate() {
            assert_eq!(
                actual,
                (full[k] * envelope_scale) * output_scale,
                "v {v} frame {k}"
            );
        }
    }
    // And a scaler at sensitivity zero is the identity: one factor only.
    let plain = admit(&voice_composed(
        1,
        StealingPolicy::None,
        Seconds::ZERO,
        NormalizedValue::FULL,
        Some(NormalizedValue::new(0.0).expect("in range")),
    ));
    let once = render(
        &plain,
        &[struck(&plain, 60, Velocity::saturating(0.5), 0, 30 * Q)],
        8,
    );
    let expected: Vec<f32> = full.iter().map(|x| x * 0.5).collect();
    assert_eq!(once, expected);
}

#[test]
fn each_note_lands_on_its_own_instance_and_the_rest_stay_at_rest() {
    // The routing, read from the kernels' own state: after two notes start, two oscillator
    // instances carry the two keys' frequencies and two envelopes are held, while the other
    // two instances of each still hold the prepared frequency and a released gate.
    use crate::node::kernels::{ENVELOPE_GATE, SINE_FREQUENCY};
    let plan = admit(&voice(4));
    let a = note(&plan, 60, 0, 12 * Q);
    let b = note(&plan, 67, 3 * Q + 5, 12 * Q);
    let mut events: Vec<PlanEvent> = [a, b].iter().flatten().copied().collect();
    events.sort_by_key(|event| event.position());
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(&plan, &events).expect("the stream fits");
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &stream).expect("the stream prepares");
    let mut arbiter = PublicationArbiter::prepare(&profile()).expect("the store is preparable");
    let _ = drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        (8 * Q) as usize,
    );

    let value = |v: f32| crate::quantities::ParameterValue::new(v).expect("finite");
    // Control indices are per kind, so the states are picked by variant first.
    let frequencies: Vec<_> = renderer
        .node_states()
        .iter()
        .filter(|state| matches!(state, crate::node::kernels::NodeState::Sine { .. }))
        .filter_map(|state| state.control_value(SINE_FREQUENCY))
        .collect();
    let gates: Vec<_> = renderer
        .node_states()
        .iter()
        .filter(|state| matches!(state, crate::node::kernels::NodeState::Envelope { .. }))
        .filter_map(|state| state.control_value(ENVELOPE_GATE))
        .collect();
    let tuning = crate::tuning::PreparedTuning::equal_temperament().expect("prepares");
    let hz = |key: u8| {
        crate::quantities::ParameterValue::from_frequency(
            tuning.frequency_of(MidiNote::new(key).expect("a keyboard position")),
        )
    };
    assert_eq!(
        frequencies,
        vec![hz(60), hz(67), value(220.0), value(220.0)],
        "the keys did not land on the two instances the identities name"
    );
    assert_eq!(
        gates,
        vec![value(1.0), value(1.0), value(0.0), value(0.0)],
        "the gates did not land on the two instances the identities name"
    );
}
