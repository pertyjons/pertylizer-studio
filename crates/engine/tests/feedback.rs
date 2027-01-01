//! Cables that close a circle (`SOUND-INV-036`).
mod common;

use perty_engine::{
    ir::{
        ExecutionScope, GraphIr, GraphIrBuilder, IrNodeKind, NodeId, PlanDeclarations, PortId,
        SignalDomain, StealingPolicy,
    },
    node::AMPLIFIER_CONTROL,
    offline::{OfflineEvent, render_offline},
    quantities::{Amplitude, ChannelLayout, Gain, Hertz, NormalizedValue, Seconds},
    time::{FrameCount, PlanPosition, SampleTime},
};

const IMPULSE: NodeId = NodeId::new(1);
const SUM: NodeId = NodeId::new(2);
const FIRST: NodeId = NodeId::new(3);
const SECOND: NodeId = NodeId::new(4);
const OUTPUT: NodeId = NodeId::new(5);
const ENVELOPE: NodeId = NodeId::new(6);
const AMPLIFIER: NodeId = NodeId::new(7);
const AT: u64 = 10;

/// A source and the sum of a circle, which goes through two gains.
fn circle(source: IrNodeKind, sum: IrNodeKind, turn: f32) -> GraphIrBuilder {
    let port = PortId::FIRST;
    let gain = |factor| IrNodeKind::Gain {
        factor: Gain::new(factor).unwrap(),
    };
    GraphIr::builder()
        .node(IMPULSE, source, ExecutionScope::Voice)
        .node(SUM, sum, ExecutionScope::Voice)
        .node(FIRST, gain(turn), ExecutionScope::Voice)
        .node(SECOND, gain(1.0), ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect((IMPULSE, port), (SUM, port), SignalDomain::Audio)
        .connect((SUM, port), (FIRST, port), SignalDomain::Audio)
        .connect((FIRST, port), (SECOND, port), SignalDomain::Audio)
        .connect_delayed((SECOND, port), (SUM, port), SignalDomain::Audio)
}

fn impulse() -> IrNodeKind {
    IrNodeKind::Impulse {
        position: PlanPosition::new(AT),
    }
}

fn heard(builder: GraphIrBuilder, from: NodeId, layout: ChannelLayout, block: u64) -> Vec<f32> {
    let port = PortId::FIRST;
    let ir = builder
        .connect((from, port), (OUTPUT, port), SignalDomain::Audio)
        .build()
        .unwrap();
    let plan = common::admit(&ir, common::profile(block, layout));
    render_offline(plan, FrameCount::new(8192), PlanPosition::ZERO, &[]).unwrap()
}

#[test]
fn each_turn_comes_one_quantum_later_whatever_the_block_is() {
    let render = |block| {
        heard(
            circle(impulse(), IrNodeKind::MonoSum, 0.5),
            SUM,
            ChannelLayout::Mono,
            block,
        )
    };
    let reference = render(64);
    for turn in 0..8 {
        let at = AT as usize + turn * 64;
        assert_eq!(reference[at], 0.5_f32.powi(turn as i32), "turn {turn}");
    }
    let sounding = reference[..512].iter().filter(|sample| **sample != 0.0);
    assert_eq!(sounding.count(), 8);
    for block in [1, 37, 512] {
        assert_eq!(render(block), reference, "block {block}");
    }
}

#[test]
fn a_sum_inside_a_voice_keeps_both_channels() {
    let sum = IrNodeKind::Mix;
    let ir = GraphIr::builder()
        .node(IMPULSE, impulse(), ExecutionScope::Voice)
        .node(SUM, sum, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (IMPULSE, PortId::FIRST),
            (SUM, PortId::FIRST),
            SignalDomain::Audio,
        )
        // The circle is stereo, and the mono source reaches both of its channels.
        .connect_delayed(
            (SUM, PortId::FIRST),
            (SUM, PortId::FIRST),
            SignalDomain::Audio,
        );
    let stereo = heard(ir, SUM, ChannelLayout::Stereo, 64);
    for turn in 0..8 {
        let at = (AT as usize + turn * 64) * 2;
        assert_eq!(stereo[at..at + 2], [1.0, 1.0], "turn {turn}");
    }
}

#[test]
fn a_circle_that_grows_without_end_stays_a_number() {
    let sine = IrNodeKind::Sine {
        frequency: Hertz::new(440.0).unwrap(),
        amplitude: Amplitude::UNITY,
    };
    let loud = heard(
        circle(sine, IrNodeKind::MonoSum, 1000.0),
        SECOND,
        ChannelLayout::Mono,
        64,
    );
    assert!(loud.iter().all(|sample| sample.is_finite()));
    assert!(loud.iter().any(|sample| sample.abs() > 1.0e8));
}

#[test]
fn a_taken_voice_does_not_hear_the_note_before() {
    let port = PortId::FIRST;
    let steady = IrNodeKind::Constant {
        level: Amplitude::new(0.25).unwrap(),
    };
    let ir = circle(steady, IrNodeKind::MonoSum, 0.9)
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .connect((SUM, port), (AMPLIFIER, port), SignalDomain::Audio)
        .connect(
            (ENVELOPE, port),
            (AMPLIFIER, AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect((AMPLIFIER, port), (OUTPUT, port), SignalDomain::Audio)
        .tuning(ExecutionScope::Voice, common::twelve_tet())
        .declaring(PlanDeclarations {
            stealing: StealingPolicy::Oldest {
                fade: FrameCount::ZERO,
            },
            ..common::compiled_notes(1)
        })
        .build()
        .unwrap();
    // The second note takes the voice inside a quantum.
    let taken = 1000;
    let plan = common::admit(&ir, common::profile(64, ChannelLayout::Mono));
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let note = |at| OfflineEvent::new(SampleTime::new(at), common::note_on(slot));
    let sound = render_offline(
        plan,
        FrameCount::new(2048),
        PlanPosition::ZERO,
        &[note(0), note(taken)],
    )
    .unwrap();
    let taken = taken as usize;
    assert!(sound[taken - 1] > 1.5, "{}", sound[taken - 1]);
    assert_eq!(sound[taken..taken + 64], sound[..64]);
    assert!(sound[taken + 64] > sound[taken + 63]);
}
