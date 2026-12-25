use super::engine::{
    compile::{RenderConfig, compile},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain, StealingPolicy,
    },
    plan::CompiledPlan,
    profile::HostProfile,
    quantities::{
        Amplitude, ChannelLayout, EventCount, HeldNoteCount, MidiNote, NormalizedValue, SampleRate,
        Seconds, Velocity,
    },
    schedule::{CompiledEvent, CompiledPayload},
    time::{FrameCount, SampleTime},
};
const ENVELOPE: NodeId = NodeId::new(2);
pub(crate) fn plan(policy: StealingPolicy, capacity: u32) -> CompiledPlan {
    let graph = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).unwrap(),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).unwrap(),
                decay: Seconds::new(0.0).unwrap(),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).unwrap(),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: super::engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(3), IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (NodeId::new(3), super::engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(capacity),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(capacity),
            stealing: policy,
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let profile = HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Mono,
    )
    .unwrap();
    compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .unwrap()
}
pub(crate) fn event(plan: &CompiledPlan, time: u64, on: bool, raw_key: u8) -> CompiledEvent {
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let key = MidiNote::new(raw_key).unwrap();
    CompiledEvent::new(
        SampleTime::new(time),
        if on {
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            }
        } else {
            CompiledPayload::NoteOff { slot, key }
        },
    )
}
