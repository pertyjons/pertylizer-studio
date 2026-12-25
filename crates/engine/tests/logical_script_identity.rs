//! PID-INV-005: full identity survives actual Control/Audio preparation and rendering.
mod common;

use perty_engine::{
    ir::{ExecutionScope, GraphIr, IrError, IrNodeKind, NodeId, PortId, SignalDomain},
    logical::{LogicalIdentityError, LogicalNodeIdentity, ProjectNamespace},
    node::AMPLIFIER_CONTROL,
    plan::CompiledPlan,
    quantities::{Amplitude, ChannelLayout},
    render::{AudioBlockMut, Renderer, TimedEvents},
    script::{
        CanonicalScriptIdentity, ProjectSeed, ScriptIdentity, ScriptIdentityError, ScriptStateId,
    },
    stream::StreamControl,
    time::{PlanPosition, SampleTime, StreamAnchor},
};

const FRAMES: usize = 512;
const ORDINAL: u64 = 0xfedc_ba98_7654_3210;
const STATE: u64 = 0x8877_6655_4433_2211;
const SEED: u64 = 0x0102_0304_0506_0708;
const IR_SCRIPT: NodeId = NodeId::new(10);
const OUT: NodeId = NodeId::new(100);
const ONE: NodeId = NodeId::new(101);
const AMP: NodeId = NodeId::new(102);

fn logical(namespace: [u8; 16], ordinal: u64, state: u64) -> CanonicalScriptIdentity {
    CanonicalScriptIdentity::new(
        LogicalNodeIdentity::new(ProjectNamespace::from_bytes(namespace), ordinal).unwrap(),
        ScriptStateId::new(state),
    )
    .unwrap()
}
fn identity() -> ScriptIdentity {
    ScriptIdentity::new_canonical(
        IR_SCRIPT,
        logical(
            std::array::from_fn(|i| u8::try_from(i).unwrap()),
            ORDINAL,
            STATE,
        ),
        ProjectSeed::new(SEED),
    )
}
fn plan(mut identity: ScriptIdentity, audio: bool, reverse: bool) -> CompiledPlan {
    let script = identity.node();
    let rate = common::rate(48_000.0);
    let program = if audio {
        identity.compile_audio("out = rand(0, 1)", rate, ChannelLayout::Mono, &[])
    } else {
        identity.compile_control("out = rand(0, 1)", rate, &[])
    }
    .unwrap();
    let full = program.canonical_identity();
    let mut builder = GraphIr::builder();
    if reverse {
        builder = builder.node(OUT, IrNodeKind::Output, ExecutionScope::Global);
    }
    builder = builder.script(program, ExecutionScope::Global);
    if !reverse {
        builder = builder.node(OUT, IrNodeKind::Output, ExecutionScope::Global);
    }
    if audio {
        builder = builder.connect(
            (script, PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    } else {
        builder = builder
            .node(
                ONE,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(AMP, IrNodeKind::Amplifier, ExecutionScope::Global)
            .connect(
                (ONE, PortId::FIRST),
                (AMP, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (script, PortId::FIRST),
                (AMP, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMP, PortId::FIRST),
                (OUT, PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    let plan = common::admit(
        &builder.build().unwrap(),
        common::profile(FRAMES as u64, ChannelLayout::Mono),
    );
    assert_eq!(plan.prepared_scripts()[0].canonical_identity(), full);
    plan
}
fn render(plan: &CompiledPlan, blocks: &[usize]) -> Vec<u32> {
    render_layout(plan, blocks, ChannelLayout::Mono)
}
fn render_layout(plan: &CompiledPlan, blocks: &[usize], layout: ChannelLayout) -> Vec<u32> {
    let (_, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut result = Vec::new();
    for &frames in blocks {
        let mut output = vec![0.0; frames * layout.channels()];
        renderer
            .render(
                AudioBlockMut::new(&mut output, frames, layout).unwrap(),
                TimedEvents::EMPTY,
            )
            .unwrap();
        result.extend(output.into_iter().map(f32::to_bits));
    }
    result
}

#[test]
fn full_identity_preserves_audio_under_ir_rebinding_recompile_and_partitioning() {
    for audio in [false, true] {
        let before = identity();
        let full = before.canonical_identity().unwrap();
        assert_eq!(full.node().ordinal(), ORDINAL);
        assert_eq!(full.state().as_u64(), STATE);
        assert_eq!(
            full.node().namespace().as_bytes(),
            std::array::from_fn(|i| u8::try_from(i).unwrap())
        );
        let expected = render(&plan(before.clone(), audio, false), &[FRAMES]);
        assert_eq!(expected[64], 0x3f63_173e, "independent Python VM oracle");
        assert!(expected[64..].windows(65).any(|pair| pair[0] != pair[64]));
        for compact in [NodeId::FIRST, NodeId::new(u32::MAX)] {
            let renamed = before.clone().with_ir_node(compact);
            assert_eq!(renamed.canonical_identity(), Some(full));
            let reordered = plan(renamed, audio, true);
            assert_eq!(render(&reordered, &[FRAMES]), expected);
            assert_eq!(render(&reordered, &vec![1; FRAMES]), expected);
            assert_eq!(render(&reordered, &[7, 59, 1, 128, 317]), expected);
        }
    }
}

#[test]
fn every_full_width_identity_component_and_project_seed_reaches_the_vm() {
    let namespace = std::array::from_fn(|i| u8::try_from(i).unwrap());
    let mut high = namespace;
    high[0] ^= 0x80;
    let mut low = namespace;
    low[8] ^= 0x80;
    for audio in [false, true] {
        let expected = render(&plan(identity(), audio, false), &[FRAMES]);
        for (ns, node, state, seed) in [
            (high, ORDINAL, STATE, SEED),
            (low, ORDINAL, STATE, SEED),
            (namespace, ORDINAL ^ (1 << 63), STATE, SEED),
            (namespace, ORDINAL, STATE ^ (1 << 63), SEED),
            (namespace, ORDINAL, STATE, SEED ^ (1 << 63)),
        ] {
            let changed = ScriptIdentity::new_canonical(
                IR_SCRIPT,
                logical(ns, node, state),
                ProjectSeed::new(seed),
            );
            assert_ne!(render(&plan(changed, audio, false), &[FRAMES]), expected);
        }
    }
}

#[test]
fn canonical_state_and_node_zero_are_rejected_without_rejecting_full_ranges() {
    let namespace = ProjectNamespace::from_bytes([0; 16]);
    assert_eq!(
        LogicalNodeIdentity::new(namespace, 0),
        Err(LogicalIdentityError::ZeroNodeOrdinal)
    );
    for ordinal in [1, u64::MAX] {
        let node = LogicalNodeIdentity::new(namespace, ordinal).unwrap();
        assert_eq!(
            CanonicalScriptIdentity::new(node, ScriptStateId::new(0)),
            Err(ScriptIdentityError::ZeroCanonicalState)
        );
        assert!(CanonicalScriptIdentity::new(node, ScriptStateId::new(u64::MAX)).is_ok());
    }
    let mut legacy = ScriptIdentity::new(IR_SCRIPT, ScriptStateId::new(0), ProjectSeed::new(0));
    assert!(
        legacy
            .compile_control("out = rand(0, 1)", common::rate(48_000.0), &[])
            .is_ok()
    );
    assert_eq!(legacy.canonical_identity(), None);
}

#[test]
fn duplicate_canonical_nodes_refuse_even_when_their_state_selectors_differ() {
    let mut a = identity();
    let mut b = ScriptIdentity::new_canonical(
        NodeId::new(11),
        logical(
            std::array::from_fn(|i| u8::try_from(i).unwrap()),
            ORDINAL,
            1,
        ),
        ProjectSeed::new(SEED),
    );
    let ir = GraphIr::builder()
        .script(
            a.compile_control("out = 1", common::rate(48_000.0), &[])
                .unwrap(),
            ExecutionScope::Global,
        )
        .script(
            b.compile_audio("out = 1", common::rate(48_000.0), ChannelLayout::Mono, &[])
                .unwrap(),
            ExecutionScope::Global,
        )
        .build();
    assert!(
        matches!(ir, Err(IrError::DuplicateLogicalScript { first: IR_SCRIPT, second, .. }) if second == NodeId::new(11))
    );
    let mut foreign = ScriptIdentity::new_canonical(
        NodeId::new(11),
        logical([99; 16], ORDINAL, STATE),
        ProjectSeed::new(SEED),
    );
    assert!(
        GraphIr::builder()
            .script(
                a.compile_control("out = 1", common::rate(48_000.0), &[])
                    .unwrap(),
                ExecutionScope::Global
            )
            .script(
                foreign
                    .compile_control("out = 1", common::rate(48_000.0), &[])
                    .unwrap(),
                ExecutionScope::Global
            )
            .build()
            .is_ok()
    );
}

#[test]
fn rebind_preserves_parameter_reservations_and_failures_preserve_the_identity() {
    let base = identity();
    let history = perty_engine::script::ScriptParameterHistory::new(
        Some(perty_engine::ir::ParameterId::new(3)),
        ["a", "b", "c"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    perty_engine::script::ScriptParameterName::try_from(name.to_owned()).unwrap(),
                    perty_engine::ir::ParameterId::new(u16::try_from(index).unwrap()),
                )
            })
            .collect(),
    )
    .unwrap();
    let mut id = ScriptIdentity::new_canonical_with_history(
        base.node(),
        base.canonical_identity().unwrap(),
        base.project_seed(),
        history,
    );
    let rate = common::rate(48_000.0);
    let first = id
        .compile_control("param a = 0.2\nparam b = 0.3\nout = a + b", rate, &[])
        .unwrap();
    let a = first.parameters()[0].id;
    let b = first.parameters()[1].id;
    let before = id.clone();
    assert!(
        id.compile_audio(
            "param new = 0.2\nout = missing",
            rate,
            ChannelLayout::Mono,
            &[]
        )
        .is_err()
    );
    assert_eq!(id, before);
    let note_source = "out.pitch = note_pitch";
    let mut experimental =
        ScriptIdentity::new(IR_SCRIPT, ScriptStateId::new(1), ProjectSeed::new(SEED));
    assert!(experimental.compile_note(note_source, rate, &[]).is_ok());
    let refusal = id.compile_note(note_source, rate, &[]).unwrap_err();
    assert_eq!(refusal.len(), 1);
    assert_eq!(
        refusal[0].message,
        "canonical Note programs require the authored occurrence seed owner"
    );
    assert_eq!(id, before);
    id = id.with_ir_node(NodeId::new(u32::MAX));
    let reordered = id
        .compile_control("param b = 0.3\nparam c = 0.4\nout = b + c", rate, &[])
        .unwrap();
    assert_eq!(reordered.parameters()[0].id, b);
    assert_ne!(reordered.parameters()[1].id, a);
    assert_ne!(reordered.parameters()[1].id, b);
    assert_eq!(reordered.canonical_identity(), first.canonical_identity());
    let restored = id
        .compile_control("param a = 0.2\nout = a", rate, &[])
        .unwrap();
    assert_eq!(restored.parameters()[0].id, a);
}

#[test]
fn offline_latency_compensation_preserves_the_same_random_stream() {
    for audio in [false, true] {
        let plan = plan(identity(), audio, false);
        let direct = render(&plan, &[FRAMES]);
        let output = perty_engine::offline::render_offline(
            plan,
            perty_engine::time::FrameCount::new((FRAMES - 64) as u64),
            PlanPosition::ZERO,
            &[],
        )
        .unwrap();
        assert_eq!(
            output.iter().copied().map(f32::to_bits).collect::<Vec<_>>(),
            direct[64..]
        );
        assert_eq!(output[0].to_bits(), 0x3f63_173e);
    }
}

// Independently chosen Python splitmix64 inputs collide after the final state
// fold. Render equality below checks that collision without using a production
// hash to choose either input; the existing first-draw golden excludes silence.
#[test]
fn equal_random_seeds_do_not_merge_distinct_logical_programs() {
    use perty_engine::{
        quantities::ParameterValue,
        schedule::{CompiledPayload, PlanEvent},
    };
    let namespace = std::array::from_fn(|i| u8::try_from(i).unwrap());
    let a = logical(namespace, ORDINAL, STATE);
    let b = logical(namespace, ORDINAL ^ 1, 0x105e_79e2_8da8_c76d);
    assert_ne!(a.node(), b.node());
    assert_ne!(a.state(), b.state());
    for audio in [false, true] {
        let first = ScriptIdentity::new_canonical(IR_SCRIPT, a, ProjectSeed::new(SEED));
        let second = ScriptIdentity::new_canonical(NodeId::new(11), b, ProjectSeed::new(SEED));
        let expected = render(&plan(first.clone(), audio, false), &[FRAMES]);
        assert_eq!(expected[64], 0x3f63_173e, "independent VM draw oracle");
        assert_eq!(
            render(&plan(second.clone(), audio, true), &[FRAMES]),
            expected
        );

        let joined = joined_collision_plan(first, second, audio);
        assert_eq!(joined.prepared_scripts().len(), 2);
        let retained: Vec<_> = joined
            .prepared_scripts()
            .iter()
            .map(|script| script.canonical_identity().unwrap())
            .collect();
        assert!(retained.contains(&a));
        assert!(retained.contains(&b));
        let first_slot = joined
            .resolve_parameter(IR_SCRIPT, perty_engine::ir::ParameterId::FIRST)
            .unwrap();
        let second_slot = joined
            .resolve_parameter(NodeId::new(11), perty_engine::ir::ParameterId::FIRST)
            .unwrap();
        assert_ne!(first_slot, second_slot);
        let events = [PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::SetParameter {
                slot: second_slot,
                value: ParameterValue::new(1.0).unwrap(),
            },
        )];
        for (events, offset) in [(&[][..], 0.0), (&events[..], 1.0)] {
            let expected_sum: Vec<_> = expected
                .iter()
                .copied()
                .enumerate()
                .map(|(frame, bits)| {
                    if frame < 64 {
                        0
                    } else {
                        let draw = f32::from_bits(bits);
                        (0.5 * draw + (draw + offset)).to_bits()
                    }
                })
                .flat_map(|bits| [bits; 2])
                .collect();
            assert_eq!(
                render_collision_events(&joined, events, &[FRAMES]),
                expected_sum
            );
            assert_eq!(
                render_collision_events(&joined, events, &[7, 59, 1, 128, 317]),
                expected_sum
            );
        }
    }
}

fn joined_collision_plan(
    first: ScriptIdentity,
    second: ScriptIdentity,
    audio: bool,
) -> CompiledPlan {
    let rate = common::rate(48_000.0);
    // Both programs have identical code, defaults and random seeds. Only their
    // complete logical identities and compact execution bindings differ.
    let history = perty_engine::script::ScriptParameterHistory::new(
        Some(perty_engine::ir::ParameterId::new(1)),
        [(
            perty_engine::script::ScriptParameterName::try_from("offset".to_owned()).unwrap(),
            perty_engine::ir::ParameterId::FIRST,
        )]
        .into_iter()
        .collect(),
    )
    .unwrap();
    let compile = |identity: &ScriptIdentity| {
        let mut identity = ScriptIdentity::new_canonical_with_history(
            identity.node(),
            identity.canonical_identity().unwrap(),
            identity.project_seed(),
            history.clone(),
        );
        let source = "param offset = 0 [0, 1]\nout = rand(0, 1) + offset";
        if audio {
            identity.compile_audio(source, rate, ChannelLayout::Mono, &[])
        } else {
            identity.compile_control(source, rate, &[])
        }
        .unwrap()
    };
    let one = compile(&first);
    let two = compile(&second);
    assert_eq!(one.parameters()[0].id, perty_engine::ir::ParameterId::FIRST);
    assert_eq!(two.parameters()[0].id, perty_engine::ir::ParameterId::FIRST);
    let mut builder = GraphIr::builder()
        .script(one, ExecutionScope::Global)
        .script(two, ExecutionScope::Global)
        .node(NodeId::new(12), IrNodeKind::Mix, ExecutionScope::Global)
        .node(OUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(12), PortId::FIRST),
            (OUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    for (script, amp) in [(IR_SCRIPT, AMP), (NodeId::new(11), NodeId::new(103))] {
        let mut source = if audio {
            script
        } else {
            let constant = NodeId::new(amp.as_raw() + 100);
            builder = builder
                .node(
                    constant,
                    IrNodeKind::Constant {
                        level: Amplitude::UNITY,
                    },
                    ExecutionScope::Global,
                )
                .node(amp, IrNodeKind::Amplifier, ExecutionScope::Global)
                .connect(
                    (constant, PortId::FIRST),
                    (amp, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (script, PortId::FIRST),
                    (amp, AMPLIFIER_CONTROL),
                    SignalDomain::Control,
                );
            amp
        };
        if script == IR_SCRIPT {
            // Asymmetry makes an update to the wrong program observable: +0.5
            // for the first, +1 for the second, +1.5 if their values alias.
            let half = NodeId::new(300);
            builder = builder
                .node(
                    half,
                    IrNodeKind::Gain {
                        factor: perty_engine::quantities::Gain::new(0.5).unwrap(),
                    },
                    ExecutionScope::Global,
                )
                .connect(
                    (source, PortId::FIRST),
                    (half, PortId::FIRST),
                    SignalDomain::Audio,
                );
            source = half;
        }
        builder = builder.connect(
            (source, PortId::FIRST),
            (NodeId::new(12), PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    common::admit(
        &builder.build().unwrap(),
        common::profile(FRAMES as u64, ChannelLayout::Stereo),
    )
}

fn render_collision_events(
    plan: &CompiledPlan,
    events: &[perty_engine::schedule::PlanEvent],
    blocks: &[usize],
) -> Vec<u32> {
    use perty_engine::{
        publish::PublicationArbiter,
        schedule::{AdmittedCompiledStream, CompiledEventScheduler},
    };
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let stream = AdmittedCompiledStream::admit(plan, events).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter =
        PublicationArbiter::prepare(&common::profile(FRAMES as u64, ChannelLayout::Stereo))
            .unwrap();
    let mut result = Vec::new();
    for &frames in blocks {
        let mut output = vec![0.0; frames * 2];
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                AudioBlockMut::new(&mut output, frames, ChannelLayout::Stereo).unwrap(),
            )
            .unwrap();
        result.extend(output.into_iter().map(f32::to_bits));
    }
    assert!(scheduler.is_complete());
    result
}
