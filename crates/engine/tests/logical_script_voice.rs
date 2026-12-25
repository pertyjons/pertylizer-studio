//! Canonical Script seeds through actual voice instances and compiled scheduling.
//! Fresh streams only; this does not qualify Script plan-state continuation.
mod common;

use perty_engine::{
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, ParameterId, PortId, SignalDomain,
        StealingPolicy,
    },
    logical::{LogicalNodeIdentity, ProjectNamespace},
    node::AMPLIFIER_CONTROL,
    plan::CompiledPlan,
    publish::PublicationArbiter,
    quantities::{
        Amplitude, ChannelLayout, HeldNoteCount, MidiNote, NormalizedValue, Seconds, Velocity,
    },
    render::AudioBlockMut,
    schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent},
    script::{
        CanonicalScriptIdentity, ProjectSeed, ScriptBinding, ScriptIdentity,
        ScriptParameterHistory, ScriptParameterName, ScriptSource, ScriptStateId,
    },
    stream::StreamControl,
    time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor},
};

const FRAMES: usize = 1024;
const ENVELOPE: NodeId = NodeId::new(20);
const GATE: NodeId = NodeId::new(30);
const RANDOM_GAIN: NodeId = NodeId::new(40);
const ONE: NodeId = NodeId::new(50);
const OUTPUT: NodeId = NodeId::new(100);
const ORDINAL: u64 = 0xfedc_ba98_7654_3210;
const STATE: u64 = 0x8877_6655_4433_2211;
const SEED: u64 = 0x0102_0304_0506_0708;

// Independently generated in Python from the full fixed-word seed and counter VM
// law, with float32 reduction/scaling/addition. No production seed/hash function
// computes these expectations. The unscaled voice-zero first draw is 0x3f63173e.
const VOICE_ZERO: [u32; 16] = [
    0x3de3173e, 0x3dc2aed5, 0x3d5c2c6c, 0x3d49992a, 0x3cda9b34, 0x3d8c5a02, 0x3dc4156d, 0x3ddfd656,
    0x3de8b3c5, 0x3dff2eea, 0x3c2d9818, 0x3c81ae98, 0x3c620c28, 0x3d9888ad, 0x3c5d40e0, 0x3d3e9310,
];
const VOICE_ONE: [u32; 16] = [
    0x3d4b5850, 0x3dabe7a2, 0x3bfbb4f0, 0x3cf2f324, 0x3d32033c, 0x3cf89458, 0x3c986dd0, 0x3bec4260,
    0x3dffc0cf, 0x3cc12990, 0x3d38a462, 0x3d167fa0, 0x3ced74a0, 0x3dac6a93, 0x3d742690, 0x3ce5beac,
];
const MIXED: [u32; 16] = [
    0x3e2461b3, 0x3e374b3c, 0x3d7ba30a, 0x3da1895e, 0x3d8fa86b, 0x3dca7f18, 0x3dea30e1, 0x3dee9a7c,
    0x3e743a4a, 0x3e17bca7, 0x3d640a68, 0x3d5756ec, 0x3d2f3d5a, 0x3e2279a0, 0x3d95bb64, 0x3d98b933,
];
#[derive(Debug, Clone, Copy)]
enum Mode {
    Control,
    AudioMono,
    AudioStereo,
}
impl Mode {
    fn layout(self) -> ChannelLayout {
        match self {
            Self::AudioStereo => ChannelLayout::Stereo,
            Self::Control | Self::AudioMono => ChannelLayout::Mono,
        }
    }
}
const MODES: [Mode; 3] = [Mode::Control, Mode::AudioMono, Mode::AudioStereo];
fn identity(namespace: [u8; 16], ordinal: u64, state: u64, seed: u64) -> ScriptIdentity {
    ScriptIdentity::new_canonical_with_history(
        NodeId::new(10),
        CanonicalScriptIdentity::new(
            LogicalNodeIdentity::new(ProjectNamespace::from_bytes(namespace), ordinal).unwrap(),
            ScriptStateId::new(state),
        )
        .unwrap(),
        ProjectSeed::new(seed),
        ScriptParameterHistory::new(
            Some(ParameterId::new(2)),
            [
                ("amount", ParameterId::FIRST),
                ("removed", ParameterId::new(1)),
            ]
            .into_iter()
            .map(|(name, id)| (ScriptParameterName::try_from(name.to_owned()).unwrap(), id))
            .collect(),
        )
        .unwrap(),
    )
}
fn base_identity() -> ScriptIdentity {
    identity(
        std::array::from_fn(|i| u8::try_from(i).unwrap()),
        ORDINAL,
        STATE,
        SEED,
    )
}
fn plan(
    identity: ScriptIdentity,
    mode: Mode,
    reverse: bool,
    stealing: StealingPolicy,
) -> CompiledPlan {
    plan_with_initial(identity, mode, reverse, stealing, None)
}
fn plan_with_initial(
    mut identity: ScriptIdentity,
    mode: Mode,
    reverse: bool,
    stealing: StealingPolicy,
    initial: Option<perty_engine::quantities::ParameterValue>,
) -> CompiledPlan {
    let script = identity.node();
    let expected_history = identity.parameter_history();
    let expected_canonical = identity.canonical_identity();
    let rate = common::rate(48_000.0);
    let program = match mode {
        Mode::Control => identity.compile_control("param amount = 0.125 [0, 1]\nout = rand(0, 1) * amount", rate, &[]),
        Mode::AudioMono => {
            identity.compile_audio("param amount = 0.125 [0, 1]\nout = rand(0, 1) * amount", rate, ChannelLayout::Mono, &[])
        }
        Mode::AudioStereo => identity.compile_audio(
            "param amount = 0.125 [0, 1]\nsrc amplitude_env = env-1.out\nout.left = rand(0, 1) * amount * amplitude_env\nout.right = rand(0, 1) * amount * amplitude_env",
            rate,
            ChannelLayout::Stereo,
            &[ScriptBinding { input: perty_script::compile::SourceInput::Module { module: "env".into(), instance: 1, member: "out".into() }, source: ScriptSource::Signal { node: ENVELOPE, port: PortId::FIRST } }],
        ),
    }
    .unwrap();
    let program = if let Some(value) = initial {
        program
            .with_initial_values(&[(ParameterId::FIRST, value)])
            .unwrap()
    } else {
        program
    };
    assert_eq!(identity.parameter_history(), expected_history);
    assert_eq!(identity.canonical_identity(), expected_canonical);
    assert_eq!(program.parameters().len(), 1);
    assert_eq!(program.parameters()[0].id, ParameterId::FIRST);
    let canonical = program.canonical_identity();
    assert_eq!(canonical, expected_canonical);
    let mut nodes = vec![
        (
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
        ),
        (OUTPUT, IrNodeKind::Output, ExecutionScope::Global),
    ];
    if !matches!(mode, Mode::AudioStereo) {
        nodes.push((GATE, IrNodeKind::Amplifier, ExecutionScope::Voice));
    }
    if matches!(mode, Mode::Control) {
        nodes.extend([
            (
                ONE,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Voice,
            ),
            (RANDOM_GAIN, IrNodeKind::Amplifier, ExecutionScope::Voice),
        ]);
    }
    let mut builder = GraphIr::builder();
    if !reverse {
        builder = builder.script(program.clone(), ExecutionScope::Voice);
    } else {
        nodes.reverse();
    }
    for (id, kind, scope) in nodes {
        builder = builder.node(id, kind, scope);
    }
    if reverse {
        builder = builder.script(program, ExecutionScope::Voice);
    }
    if matches!(mode, Mode::Control) {
        builder = builder
            .connect(
                (ONE, PortId::FIRST),
                (RANDOM_GAIN, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (script, PortId::FIRST),
                (RANDOM_GAIN, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (RANDOM_GAIN, PortId::FIRST),
                (GATE, PortId::FIRST),
                SignalDomain::Audio,
            );
    } else if matches!(mode, Mode::AudioMono) {
        builder = builder.connect(
            (script, PortId::FIRST),
            (GATE, PortId::FIRST),
            SignalDomain::Audio,
        );
    }
    // One authored cable per port; the output sums exactly two voice instances.
    // Neither sum order can change the bits under compact rebinding.
    if matches!(mode, Mode::AudioStereo) {
        // The explicit per-voice envelope binding gates both stereo channels.
        builder = builder.connect(
            (script, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        );
    } else {
        builder = builder
            .connect(
                (ENVELOPE, PortId::FIRST),
                (GATE, AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (GATE, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            );
    }
    let mut declarations = common::compiled_notes(2);
    declarations.held_notes = HeldNoteCount::measured(2);
    declarations.stealing = stealing;
    let plan = common::admit(
        &builder.declaring(declarations).build().unwrap(),
        common::profile(u64::try_from(FRAMES).unwrap(), mode.layout()),
    );
    assert_eq!(plan.voice_instances().get(), 2);
    assert_eq!(plan.note_producer_ranges(), [HeldNoteCount::measured(2)]);
    assert_eq!(plan.stealing(), stealing);
    assert_eq!(plan.prepared_scripts().len(), 1);
    assert_eq!(plan.prepared_scripts()[0].canonical_identity(), canonical);
    plan
}
fn note(plan: &CompiledPlan, at: u64, key: u8, velocity: Option<Velocity>) -> PlanEvent {
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let key = MidiNote::new(key).unwrap();
    let payload = match velocity {
        Some(velocity) => CompiledPayload::NoteOn {
            slot,
            key,
            velocity,
        },
        None => CompiledPayload::NoteOff { slot, key },
    };
    PlanEvent::new(PlanPosition::new(at), payload)
}
fn held(plan: &CompiledPlan, velocities: [Velocity; 2]) -> Vec<PlanEvent> {
    vec![
        note(plan, 0, 60, Some(velocities[0])),
        note(plan, 0, 61, Some(velocities[1])),
        note(plan, 512, 60, None),
        note(plan, 512, 61, None),
    ]
}
fn render(plan: &CompiledPlan, events: &[PlanEvent], partition: &[usize]) -> Vec<f32> {
    assert_eq!(partition.iter().sum::<usize>(), FRAMES);
    let layout = plan.channel_layout();
    let channels = layout.channels();
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let admitted = AdmittedCompiledStream::admit(plan, events).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &admitted).unwrap();
    let mut publication =
        PublicationArbiter::prepare(&common::profile(u64::try_from(FRAMES).unwrap(), layout))
            .unwrap();
    let mut result = Vec::with_capacity(FRAMES * channels);
    for &frames in partition {
        let mut block = vec![0.0; frames * channels];
        scheduler
            .render(
                &mut renderer,
                &mut publication,
                AudioBlockMut::new(&mut block, frames, layout).unwrap(),
            )
            .unwrap();
        result.extend(block);
    }
    assert!(scheduler.is_complete());
    assert_eq!(renderer.diagnostics().late_events(), 0);
    result
}
fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|v| v.to_bits()).collect()
}
fn first_draw_frame(mode: Mode, index: usize) -> usize {
    match mode {
        Mode::Control => index * usize::try_from(QUANTUM_FRAMES).unwrap(),
        Mode::AudioMono => index,
        Mode::AudioStereo => index / 2,
    }
}
#[test]
fn both_voice_instances_and_their_sum_match_independent_vm_goldens() {
    for mode in MODES {
        let plan = plan(base_identity(), mode, false, StealingPolicy::None);
        let channels = mode.layout().channels();
        for (velocities, expected) in [
            ([Velocity::FULL, Velocity::SILENT], VOICE_ZERO),
            ([Velocity::SILENT, Velocity::FULL], VOICE_ONE),
            ([Velocity::FULL, Velocity::FULL], MIXED),
        ] {
            let samples = render(&plan, &held(&plan, velocities), &[FRAMES]);
            assert!(samples.iter().any(|v| *v > 0.0));
            let count = if matches!(mode, Mode::Control) { 8 } else { 16 };
            for (i, &expected) in expected.iter().enumerate().take(count) {
                let channel = if matches!(mode, Mode::AudioStereo) {
                    i % 2
                } else {
                    0
                };
                let sample = (usize::try_from(QUANTUM_FRAMES).unwrap() + first_draw_frame(mode, i))
                    * channels
                    + channel;
                assert_eq!(
                    samples[sample].to_bits(),
                    expected,
                    "{mode:?} draw {i} {velocities:?}"
                );
            }
        }
    }
}
#[test]
fn fresh_voice_streams_ignore_compact_ids_storage_order_and_callback_partition() {
    for mode in MODES {
        let base = base_identity();
        let before = plan(base.clone(), mode, false, StealingPolicy::None);
        for velocities in [
            [Velocity::FULL, Velocity::SILENT],
            [Velocity::SILENT, Velocity::FULL],
            [Velocity::FULL; 2],
        ] {
            let expected = render(&before, &held(&before, velocities), &[FRAMES]);
            for id in [NodeId::FIRST, NodeId::new(u32::MAX)] {
                let rebound = base.clone().with_ir_node(id);
                assert_eq!(rebound.parameter_history(), base.parameter_history());
                let after = plan(rebound, mode, true, StealingPolicy::None);
                for partition in [vec![FRAMES], vec![1; FRAMES], vec![7, 59, 1, 128, 317, 512]] {
                    assert_eq!(
                        bits(&render(&after, &held(&after, velocities), &partition)),
                        bits(&expected),
                        "{mode:?} {id:?} {velocities:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn full_namespace_node_state_and_project_seed_reach_actual_voice_vms() {
    let namespace = std::array::from_fn(|i| u8::try_from(i).unwrap());
    let mut high = namespace;
    high[0] ^= 0x80;
    let mut low = namespace;
    low[8] ^= 0x80;
    for mode in MODES {
        let before = plan(base_identity(), mode, false, StealingPolicy::None);
        let expected = render(&before, &held(&before, [Velocity::FULL; 2]), &[FRAMES]);
        for (ns, node, state, seed) in [
            (high, ORDINAL, STATE, SEED),
            (low, ORDINAL, STATE, SEED),
            (namespace, ORDINAL ^ (1 << 63), STATE, SEED),
            (namespace, ORDINAL, STATE ^ (1 << 63), SEED),
            (namespace, ORDINAL, STATE, SEED ^ (1 << 63)),
        ] {
            let changed = plan(
                identity(ns, node, state, seed),
                mode,
                false,
                StealingPolicy::None,
            );
            assert_ne!(
                bits(&render(
                    &changed,
                    &held(&changed, [Velocity::FULL; 2]),
                    &[FRAMES]
                )),
                bits(&expected),
                "{mode:?}"
            );
        }
    }
}
#[test]
fn released_index_reuse_continues_its_absolute_time_stream() {
    for mode in MODES {
        let plan = plan(base_identity(), mode, false, StealingPolicy::None);
        let channels = mode.layout().channels();
        let continuous = render(
            &plan,
            &held(&plan, [Velocity::FULL, Velocity::SILENT]),
            &[FRAMES],
        );
        let events = [
            note(&plan, 0, 60, Some(Velocity::FULL)),
            note(&plan, 0, 61, Some(Velocity::SILENT)),
            note(&plan, 128, 60, None),
            note(&plan, 256, 60, Some(Velocity::FULL)),
            note(&plan, 512, 60, None),
            note(&plan, 512, 61, None),
        ];
        for partition in [vec![FRAMES], vec![1; FRAMES], vec![7, 59, 1, 128, 317, 512]] {
            let reused = render(&plan, &events, &partition);
            for frame in 0..FRAMES {
                for channel in 0..channels {
                    let at = frame * channels + channel;
                    let expected = if (192..320).contains(&frame) {
                        0.0
                    } else {
                        continuous[at]
                    };
                    assert_eq!(
                        reused[at].to_bits(),
                        expected.to_bits(),
                        "{mode:?} frame {frame}"
                    );
                }
            }
            assert_ne!(
                &reused[64 * channels..80 * channels],
                &reused[320 * channels..336 * channels]
            );
        }
    }
}
#[test]
fn same_note_retrigger_steal_keeps_the_running_script_counter() {
    for mode in MODES {
        let plan = plan(
            base_identity(),
            mode,
            false,
            StealingPolicy::SameNote {
                fade: FrameCount::ZERO,
            },
        );
        let channels = mode.layout().channels();
        let running = render(
            &plan,
            &held(&plan, [Velocity::SILENT, Velocity::FULL]),
            &[FRAMES],
        );
        // Both indices are held silently. Only a real same-key retrigger at the
        // declared boundary makes index one audible; a dropped event stays silent.
        // A boundary avoids the stereo probe's quantum-held envelope input cadence.
        let events = [
            note(&plan, 0, 60, Some(Velocity::SILENT)),
            note(&plan, 0, 61, Some(Velocity::SILENT)),
            note(&plan, 256, 61, Some(Velocity::FULL)),
            note(&plan, 512, 60, None),
            note(&plan, 512, 61, None),
        ];
        assert_ne!(
            &running[64 * channels..80 * channels],
            &running[320 * channels..336 * channels]
        );
        for partition in [vec![FRAMES], vec![1; FRAMES], vec![7, 59, 1, 128, 317, 512]] {
            let actual = render(&plan, &events, &partition);
            assert!(actual[..320 * channels].iter().all(|v| *v == 0.0));
            assert!(
                actual[320 * channels..336 * channels]
                    .iter()
                    .any(|v| *v > 0.0)
            );
            assert_eq!(
                bits(&actual[320 * channels..]),
                bits(&running[320 * channels..]),
                "{mode:?}"
            );
        }
    }
}

#[test]
fn non_retrigger_steal_resets_audio_exactly_and_control_at_the_next_boundary() {
    for mode in MODES {
        let plan = plan(
            base_identity(),
            mode,
            false,
            StealingPolicy::Oldest {
                fade: FrameCount::ZERO,
            },
        );
        let channels = mode.layout().channels();
        let continuous = render(
            &plan,
            &held(&plan, [Velocity::FULL, Velocity::SILENT]),
            &[FRAMES],
        );
        let events = [
            note(&plan, 0, 60, Some(Velocity::FULL)),
            note(&plan, 0, 61, Some(Velocity::SILENT)),
            note(&plan, 257, 62, Some(Velocity::FULL)),
            note(&plan, 512, 62, None),
            note(&plan, 512, 61, None),
        ];
        let expected_reset = if matches!(mode, Mode::Control) {
            320
        } else {
            257
        };
        for partition in [vec![FRAMES], vec![1; FRAMES], vec![7, 59, 1, 128, 317, 512]] {
            let reset = render(&plan, &events, &partition);
            assert_eq!(
                bits(&reset[..(expected_reset + 64) * channels]),
                bits(&continuous[..(expected_reset + 64) * channels])
            );
            for (i, &golden) in VOICE_ZERO.iter().enumerate() {
                let frame = expected_reset + first_draw_frame(mode, i);
                if frame >= 512 {
                    break;
                }
                let channel = if matches!(mode, Mode::AudioStereo) {
                    i % 2
                } else {
                    0
                };
                assert_eq!(
                    reset[(frame + 64) * channels + channel].to_bits(),
                    golden,
                    "{mode:?} reset draw {i}"
                );
            }
            assert_ne!(
                bits(&reset[(expected_reset + 64) * channels..(expected_reset + 80) * channels]),
                bits(
                    &continuous[(expected_reset + 64) * channels..(expected_reset + 80) * channels]
                )
            );
        }
    }
}

#[test]
fn stored_initial_knob_values_reach_both_actual_voice_instances_without_reseeding() {
    for mode in MODES {
        let original = plan(base_identity(), mode, false, StealingPolicy::None);
        let changed = plan_with_initial(
            base_identity(),
            mode,
            true,
            StealingPolicy::None,
            Some(perty_engine::quantities::ParameterValue::new(0.0625).unwrap()),
        );
        for velocities in [
            [Velocity::FULL, Velocity::SILENT],
            [Velocity::SILENT, Velocity::FULL],
            [Velocity::FULL; 2],
        ] {
            let events = held(&original, velocities);
            let reference = render(&original, &events, &[FRAMES]);
            assert!(reference.iter().any(|sample| *sample != 0.0));
            let expected: Vec<_> = reference
                .iter()
                .map(|sample| (sample * 0.5).to_bits())
                .collect();
            // Each isolated voice and their mix retain the exact random draws;
            // only the authored power-of-two gain changes.
            let events = held(&changed, velocities);
            assert_eq!(bits(&render(&changed, &events, &[FRAMES])), expected);
            assert_eq!(
                bits(&render(&changed, &events, &[7, 59, 1, 128, 829])),
                expected
            );
        }
    }
}
