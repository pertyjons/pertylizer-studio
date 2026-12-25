//! P07-S006: sample cadence, explicit channels and countable maximum-polyphony work.
mod common;
use perty_engine::render::Renderer;
use perty_engine::{
    ir::{ExecutionScope, GraphIr, GraphIrBuilder, IrNodeKind, NodeId, PortId, SignalDomain},
    quantities::ChannelLayout,
    script::{
        ProjectSeed, ScriptBinding, ScriptChannel, ScriptIdentity, ScriptProgram, ScriptSource,
        ScriptStateId,
    },
    time::{FrameCount, PlanPosition},
};
const SCRIPT: NodeId = NodeId::new(30);
const OUTPUT: NodeId = NodeId::new(31);
const INPUT: NodeId = NodeId::new(32);
const FRAMES: usize = 512;
fn audio(
    node: NodeId,
    source: &str,
    layout: ChannelLayout,
    bindings: &[ScriptBinding],
) -> ScriptProgram {
    ScriptIdentity::new(node, ScriptStateId::new(1), ProjectSeed::new(2))
        .compile_audio(source, common::rate(48000.0), layout, bindings)
        .expect("program")
}
fn graph(program: ScriptProgram, scope: ExecutionScope) -> GraphIrBuilder {
    GraphIr::builder()
        .script(program, scope)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SCRIPT, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
}
fn render(ir: &GraphIr, layout: ChannelLayout) -> Vec<f32> {
    perty_engine::offline::render_offline(
        common::admit(ir, common::profile(FRAMES as u64, layout)),
        FrameCount::new(FRAMES as u64),
        PlanPosition::ZERO,
        &[],
    )
    .expect("render")
}
#[test]
fn audio_state_advances_per_sample_under_every_partition() {
    use perty_engine::{
        render::{AudioBlockMut, TimedEvents},
        stream::StreamControl,
        time::{SampleTime, StreamAnchor},
    };
    let ir = graph(
        audio(SCRIPT, "out = accum(0.125)", ChannelLayout::Mono, &[]),
        ExecutionScope::Global,
    )
    .build()
    .expect("IR");
    let plan = common::admit(&ir, common::profile(FRAMES as u64, ChannelLayout::Mono));
    let expected: Vec<_> = (0..FRAMES)
        .map(|i| {
            if i < 64 {
                0.0_f32.to_bits()
            } else {
                ((i - 63) as f32 * 0.125).to_bits()
            }
        })
        .collect();
    for chunks in [
        vec![FRAMES],
        vec![1; FRAMES],
        vec![64; 8],
        vec![7, 59, 1, 128, 317],
    ] {
        let (_, mut renderer) = StreamControl::open(
            plan.clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .expect("stream");
        let mut output = Vec::new();
        for frames in chunks {
            let mut buffer = vec![0.0; frames];
            renderer
                .render(
                    AudioBlockMut::new(&mut buffer, frames, ChannelLayout::Mono).expect("block"),
                    TimedEvents::EMPTY,
                )
                .expect("render");
            output.extend(buffer.into_iter().map(f32::to_bits));
        }
        assert_eq!(output, expected);
    }
}
#[test]
fn stereo_bindings_read_both_channels_at_each_sample() {
    use perty_script::AudioInputChannel;
    let bindings = [
        ScriptBinding {
            input: perty_script::compile::SourceInput::AudioIn(AudioInputChannel::Left),
            source: ScriptSource::AudioSignal {
                node: INPUT,
                port: PortId::FIRST,
                layout: ChannelLayout::Stereo,
                channel: ScriptChannel::Left,
            },
        },
        ScriptBinding {
            input: perty_script::compile::SourceInput::AudioIn(AudioInputChannel::Right),
            source: ScriptSource::AudioSignal {
                node: INPUT,
                port: PortId::FIRST,
                layout: ChannelLayout::Stereo,
                channel: ScriptChannel::Right,
            },
        },
    ];
    let ir = graph(
        audio(
            SCRIPT,
            "out.left = in_r * 2\nout.right = in_l + 1",
            ChannelLayout::Stereo,
            &bindings,
        ),
        ExecutionScope::Global,
    )
    .script(
        audio(
            INPUT,
            "out.left = accum(0.125)\nout.right = accum(0.25)",
            ChannelLayout::Stereo,
            &[],
        ),
        ExecutionScope::Global,
    )
    .build()
    .expect("IR");
    for (index, frame) in render(&ir, ChannelLayout::Stereo)
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
    {
        assert_eq!(
            *frame,
            [(index + 1) as f32 * 0.5, (index + 1) as f32 * 0.125 + 1.0]
        );
    }
}
#[test]
fn bare_stereo_duplicates_but_an_unwritten_channel_is_silent() {
    for (source, expected) in [
        ("out = 0.25", [0.25, 0.25]),
        ("out.left = 0.25", [0.25, 0.0]),
        ("out.right = 0.25", [0.0, 0.25]),
    ] {
        let ir = graph(
            audio(SCRIPT, source, ChannelLayout::Stereo, &[]),
            ExecutionScope::Global,
        )
        .build()
        .expect("IR");
        assert!(
            render(&ir, ChannelLayout::Stereo)
                .as_chunks::<2>()
                .0
                .iter()
                .all(|frame| *frame == expected)
        );
    }
}
#[test]
fn first_sample_and_time_integration_use_the_audio_clock() {
    let ir = graph(
        audio(
            SCRIPT,
            "out = first_sample + phasor(375)",
            ChannelLayout::Mono,
            &[],
        ),
        ExecutionScope::Global,
    )
    .build()
    .expect("IR");
    let result = render(&ir, ChannelLayout::Mono);
    assert_eq!(result[0], 1.0 + 1.0 / 128.0);
    // An exact binary phase increment, independent of libm rounding.
    for (index, pair) in result.windows(2).enumerate().skip(1) {
        let expected = if pair[0] + 1.0 / 128.0 >= 1.0 {
            pair[0] + 1.0 / 128.0 - 1.0
        } else {
            pair[0] + 1.0 / 128.0
        };
        assert_eq!(pair[1], expected, "frame {}", index + 1);
    }
}
#[test]
fn oversampled_audio_and_control_scripts_keep_their_wall_clock_cadence() {
    use perty_engine::{
        node::kernels::PreparedNode, oversampling::InstrumentRate, quantities::Seconds,
        tuning::PreparedTuning,
    };
    let identity = |node| ScriptIdentity::new(node, ScriptStateId::new(1), ProjectSeed::new(2));
    for rate in [InstrumentRate::Double, InstrumentRate::Quadruple] {
        let base = common::rate(48_000.0);
        let audio_rate = rate.effective(base).unwrap();
        let audio = identity(SCRIPT)
            .compile_audio("out = phasor(375)", audio_rate, ChannelLayout::Mono, &[])
            .unwrap();
        let control = identity(INPUT)
            .compile_control("out = phasor(3)", base, &[])
            .unwrap();
        let ir = graph(audio, ExecutionScope::Voice)
            .script(control, ExecutionScope::Voice)
            .instrument_scope(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
                Seconds::ZERO,
                rate,
            )
            .build()
            .unwrap();
        let plan = common::admit(&ir, common::profile(FRAMES as u64, ChannelLayout::Mono));
        let rates: Vec<_> = plan
            .prepared_nodes()
            .iter()
            .filter_map(|node| match node {
                PreparedNode::Script { rate, .. } => Some(*rate),
                _ => None,
            })
            .collect();
        assert!(rates.contains(&audio_rate.as_f32()) && rates.contains(&750.0));
        let result = render(&ir, ChannelLayout::Mono);
        assert_eq!(&result[128..256], &result[256..384]);
        assert_ne!(&result[128..192], &result[192..256]);
    }
}

#[test]
fn audio_work_uses_actual_cadence_and_the_configured_voice_ceiling() {
    use perty_engine::{
        compile::{RenderConfig, compile},
        diagnostics::CompileWarning,
        ir::{NoteProducerDeclaration, PlanDeclarations},
        quantities::{EventCount, HeldNoteCount},
    };
    let program = audio(
        SCRIPT,
        "arr scale = [0, 2, 4, 5, 7, 9, 11]\nout = scale_snap(accum(0.125), scale)",
        ChannelLayout::Mono,
        &[],
    );
    let instructions = program.work().instructions().get();
    assert_eq!(
        program.vm_work_per_evaluation().get(),
        u64::from(instructions) + 3 * 7
    );
    let profile = common::profile(FRAMES as u64, ChannelLayout::Mono);
    let estimate = program
        .audio_cost(
            ExecutionScope::Voice,
            &profile,
            perty_engine::oversampling::InstrumentRate::Base,
        )
        .expect("Audio cost");
    assert_eq!(
        estimate.voices,
        profile.limits().voices().maximum_voices_per_instrument()
    );
    assert_eq!(
        estimate.per_quantum.get(),
        (u64::from(instructions) + 21) * 64 * u64::from(estimate.voices.get())
    );
    let ir = graph(program, ExecutionScope::Voice)
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: EventCount::NONE,
            }],
            ..PlanDeclarations::default()
        })
        .build()
        .expect("IR");
    assert_eq!(
        ir.script_instructions_per_quantum().0.get(),
        u64::from(instructions) * 64 * 2
    );
    let outcome = compile(&ir, &RenderConfig::new(profile));
    assert!(outcome.warnings().iter().any(|warning| matches!(warning, CompileWarning::AudioScriptWork { estimate: found } if *found == estimate)));
    assert!(outcome.into_plan().is_ok(), "the work warning is advisory");
}
#[test]
fn output_and_input_shape_mismatches_are_refused() {
    let mut identity = ScriptIdentity::new(SCRIPT, ScriptStateId::new(1), ProjectSeed::new(2));
    assert!(
        identity
            .compile_audio(
                "out.right = 1",
                common::rate(48000.0),
                ChannelLayout::Mono,
                &[]
            )
            .is_err()
    );
    let bindings = [ScriptBinding {
        input: perty_script::compile::SourceInput::AudioIn(perty_script::AudioInputChannel::Right),
        source: ScriptSource::AudioSignal {
            node: INPUT,
            port: PortId::FIRST,
            layout: ChannelLayout::Mono,
            channel: ScriptChannel::Right,
        },
    }];
    let ir = graph(
        audio(SCRIPT, "out = in_r", ChannelLayout::Mono, &bindings),
        ExecutionScope::Global,
    )
    .script(
        audio(INPUT, "out = 1", ChannelLayout::Mono, &[]),
        ExecutionScope::Global,
    )
    .build()
    .expect("IR");
    assert!(matches!(
        common::refuse(&ir, common::profile(FRAMES as u64, ChannelLayout::Mono)),
        perty_engine::diagnostics::CompileError::ScriptBinding {
            reason: perty_engine::script::ScriptBindingFault::AudioSignal { .. },
            ..
        }
    ));
}

#[test]
fn audio_local_automation_uses_the_central_quantum_parameter_slot() {
    use perty_engine::{quantities::ParameterValue, schedule::CompiledPayload};
    let program = audio(
        SCRIPT,
        "param step = 0.125 [0, 1]\nout = accum(step)",
        ChannelLayout::Mono,
        &[],
    );
    let parameter = program.parameters()[0].id;
    let ir = graph(program, ExecutionScope::Global).build().expect("IR");
    let plan = common::admit(&ir, common::profile(FRAMES as u64, ChannelLayout::Mono));
    let event = perty_engine::offline::OfflineEvent::new(
        perty_engine::time::SampleTime::new(65),
        CompiledPayload::SetParameter {
            slot: plan
                .resolve_parameter(SCRIPT, parameter)
                .expect("ordinary parameter slot"),
            value: ParameterValue::new(0.25).expect("value"),
        },
    );
    let output = perty_engine::offline::render_offline(
        plan,
        FrameCount::new(FRAMES as u64),
        PlanPosition::ZERO,
        &[event],
    )
    .expect("render");
    for (frame, value) in output.into_iter().enumerate() {
        let expected = if frame < 128 {
            (frame + 1) as f32 * 0.125
        } else {
            16.0 + (frame - 127) as f32 * 0.25
        };
        assert_eq!(value, expected, "frame {frame}");
    }
}

#[test]
fn audio_signal_cycles_and_scope_errors_retain_the_source_span() {
    use perty_engine::{diagnostics::CompileError, script::ScriptBindingFault};
    let binding = |node| ScriptBinding {
        input: perty_script::compile::SourceInput::Module {
            module: "lfo".to_owned(),
            instance: 1,
            member: "out".to_owned(),
        },
        source: ScriptSource::AudioSignal {
            node,
            port: PortId::FIRST,
            layout: ChannelLayout::Mono,
            channel: ScriptChannel::Left,
        },
    };
    let source = "src x = lfo-1.out\nout = x";
    let cycle = graph(
        audio(SCRIPT, source, ChannelLayout::Mono, &[binding(SCRIPT)]),
        ExecutionScope::Global,
    )
    .build()
    .expect("IR");
    assert!(
        matches!(common::refuse(&cycle, common::profile(FRAMES as u64, ChannelLayout::Mono)), CompileError::ScriptBinding { span, reason: ScriptBindingFault::Cycle { .. }, .. } if span.start > 0)
    );
    let scope = graph(
        audio(SCRIPT, source, ChannelLayout::Mono, &[binding(INPUT)]),
        ExecutionScope::Global,
    )
    .script(
        audio(INPUT, "out = 1", ChannelLayout::Mono, &[]),
        ExecutionScope::Voice,
    )
    .build()
    .expect("IR");
    assert!(
        matches!(common::refuse(&scope, common::profile(FRAMES as u64, ChannelLayout::Mono)), CompileError::ScriptBinding { span, reason: ScriptBindingFault::Scope { .. }, .. } if span.start > 0)
    );
}

#[test]
fn nonzero_state_initializers_apply_at_start_and_affect_state_layout() {
    let p1 = audio(
        SCRIPT,
        "state y = 1.5\nlet prev = y\ny = y + 0.25\nout = prev",
        ChannelLayout::Mono,
        &[],
    );
    let p2 = audio(
        SCRIPT,
        "state y = 2.0\nlet prev = y\ny = y + 0.25\nout = prev",
        ChannelLayout::Mono,
        &[],
    );
    assert_ne!(
        p1.state_layout(),
        p2.state_layout(),
        "changing a declared state initializer must invalidate state layout compatibility"
    );
    let ir = graph(p1, ExecutionScope::Global).build().expect("IR");
    let out = render(&ir, ChannelLayout::Mono);
    assert_eq!(out[0], 1.5);
    assert_eq!(out[1], 1.75);
    assert_eq!(out[2], 2.0);
    assert_eq!(out[10], 4.0);
}

#[test]
fn delay_lines_render_causally_and_account_exact_memory_in_mono_and_stereo() {
    use perty_script::AudioInputChannel;
    let mono_binding = [ScriptBinding {
        input: perty_script::compile::SourceInput::AudioIn(AudioInputChannel::Left),
        source: ScriptSource::AudioSignal {
            node: INPUT,
            port: PortId::FIRST,
            layout: ChannelLayout::Mono,
            channel: ScriptChannel::Left,
        },
    }];
    let no_delay_ir = graph(
        audio(SCRIPT, "out = in", ChannelLayout::Mono, &mono_binding),
        ExecutionScope::Global,
    )
    .script(
        audio(INPUT, "out = accum(1)", ChannelLayout::Mono, &[]),
        ExecutionScope::Global,
    )
    .build()
    .expect("no-delay IR");
    let delay_ir = graph(
        audio(
            SCRIPT,
            "delay d[64]\nlet tap = delay_read(d, 2)\ndelay_write(d, in)\nout = tap",
            ChannelLayout::Mono,
            &mono_binding,
        ),
        ExecutionScope::Global,
    )
    .script(
        audio(INPUT, "out = accum(1)", ChannelLayout::Mono, &[]),
        ExecutionScope::Global,
    )
    .build()
    .expect("delay IR");
    assert_eq!(
        delay_ir.mutable_bytes(0, common::rate(48000.0)).0.get(),
        no_delay_ir.mutable_bytes(0, common::rate(48000.0)).0.get() + 64 * 4,
        "delay history bytes must be accounted byte-for-byte in GraphIr mutable memory budget"
    );
    let out = render(&delay_ir, ChannelLayout::Mono);
    assert_eq!(out[0], 0.0);
    assert_eq!(out[1], 0.0);
    assert_eq!(out[2], 1.0);
    assert_eq!(out[3], 2.0);
    assert_eq!(out[4], 3.0);

    // Stereo script with 64-sample delay line (packed as 32 stereo frames).
    let stereo_binding = [ScriptBinding {
        input: perty_script::compile::SourceInput::AudioIn(AudioInputChannel::Left),
        source: ScriptSource::AudioSignal {
            node: INPUT,
            port: PortId::FIRST,
            layout: ChannelLayout::Stereo,
            channel: ScriptChannel::Left,
        },
    }];
    let stereo_ir = graph(
        audio(
            SCRIPT,
            "delay d[64]\nlet tap = delay_read(d, 2)\ndelay_write(d, in_l)\nout.left = tap\nout.right = tap * 0.5",
            ChannelLayout::Stereo,
            &stereo_binding,
        ),
        ExecutionScope::Global,
    )
    .script(
        audio(INPUT, "out.left = accum(1)\nout.right = 0", ChannelLayout::Stereo, &[]),
        ExecutionScope::Global,
    )
    .build()
    .expect("stereo delay IR");
    let stereo_out = render(&stereo_ir, ChannelLayout::Stereo);
    assert_eq!(stereo_out[0], 0.0);
    assert_eq!(stereo_out[1], 0.0);
    assert_eq!(stereo_out[4], 1.0);
    assert_eq!(stereo_out[5], 0.5);
    assert_eq!(stereo_out[6], 2.0);
    assert_eq!(stereo_out[7], 1.0);
}

#[test]
fn new_v2_audio_builtins_render_end_to_end() {
    // dc_block attenuates a constant DC input over time.
    let dc_ir = graph(
        audio(SCRIPT, "out = dc_block(1)", ChannelLayout::Mono, &[]),
        ExecutionScope::Global,
    )
    .build()
    .expect("dc IR");
    let dc_out = render(&dc_ir, ChannelLayout::Mono);
    assert!((dc_out[0] - 1.0).abs() < 1e-5);
    assert!(dc_out[511] < dc_out[0] && dc_out[511] > 0.0);

    // z1 unit delay + fold + dbtoa + ftom + table_wrap.
    let dsp_ir = graph(
        audio(
            SCRIPT,
            "arr w = [0, 1, 0, -1]\nlet s = z1(accum(1))\nout = table_wrap(w, s * 0.5) + fold(dbtoa(0) - 1, -1, 1) + (ftom(440) - 69)",
            ChannelLayout::Mono,
            &[],
        ),
        ExecutionScope::Global,
    )
    .build()
    .expect("dsp IR");
    let dsp_out = render(&dsp_ir, ChannelLayout::Mono);
    assert!((dsp_out[0] - 0.0).abs() < 1e-4); // s=0 -> w[0]=0
    assert!((dsp_out[1] - 0.5).abs() < 1e-4); // s=1 -> pos=0.5 -> 0.5
    assert!((dsp_out[2] - 1.0).abs() < 1e-4); // s=2 -> pos=1.0 -> 1.0
    assert!((dsp_out[8] - 0.0).abs() < 1e-4); // s=8 -> pos=4.0 wraps to 0.0
}
