//! Logical physical providers feed actual Core bindings and retain admission checks.
mod common;

use perty_engine::{
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, ParameterId, PortId, SignalDomain, parameters,
    },
    logical::{
        LogicalNodeIdentity, LogicalNodeMap, LogicalNodeMapError, LogicalScriptBinding,
        LogicalScriptSource, ProjectNamespace,
    },
    node::{ModulationLaw, NodeKindId, ParameterUnit},
    plan::CompiledPlan,
    quantities::{Amplitude, ChannelLayout, Hertz, ParameterValue},
    schedule::{CompiledPayload, PlanEvent},
    script::{
        CanonicalScriptIdentity, ParameterRead, PreparedScriptSource, ProjectSeed, ScriptChannel,
        ScriptIdentity, ScriptParameterHistory, ScriptParameterName, ScriptProgram, ScriptStateId,
    },
    time::PlanPosition,
};

fn logical(ordinal: u64) -> LogicalNodeIdentity {
    LogicalNodeIdentity::new(ProjectNamespace::from_bytes([31; 16]), ordinal).unwrap()
}
fn identity(slot: NodeId, ordinal: u64) -> ScriptIdentity {
    ScriptIdentity::new_canonical(
        slot,
        CanonicalScriptIdentity::new(logical(ordinal), ScriptStateId::new(7)).unwrap(),
        ProjectSeed::new(8),
    )
}
fn knob(slot: NodeId) -> ScriptProgram {
    let history = ScriptParameterHistory::new(
        Some(ParameterId::new(2)),
        vec![
            (
                ScriptParameterName::try_from("retired".to_owned()).unwrap(),
                ParameterId::FIRST,
            ),
            (
                ScriptParameterName::try_from("active".to_owned()).unwrap(),
                ParameterId::new(1),
            ),
        ],
    )
    .unwrap();
    ScriptIdentity::new_canonical_with_history(
        slot,
        CanonicalScriptIdentity::new(logical(u64::MAX), ScriptStateId::new(7)).unwrap(),
        ProjectSeed::new(8),
        history,
    )
    .compile_control(
        "param active = 0.25 [-1, 2]\nout = active",
        common::rate(48_000.0),
        &[],
    )
    .unwrap()
    .with_initial_values(&[(ParameterId::new(1), ParameterValue::new(0.125).unwrap())])
    .unwrap()
}
fn sine() -> IrNodeKind {
    IrNodeKind::Sine {
        frequency: Hertz::new(123.0).unwrap(),
        amplitude: Amplitude::new(0.25).unwrap(),
    }
}

#[test]
fn installed_metadata_shares_native_discovery_and_preserves_dynamic_id_range_and_initial_value() {
    let native = NodeId::new(30);
    let script = NodeId::new(40);
    let graph = GraphIr::builder()
        .logical_node(native, logical(3), sine(), ExecutionScope::Global)
        .script(knob(script), ExecutionScope::Global)
        .build()
        .unwrap();
    let map = LogicalNodeMap::new(
        &graph,
        ChannelLayout::Mono,
        [(logical(3), native), (logical(u64::MAX), script)],
    )
    .unwrap();
    let (_, actual) = map
        .parameter(logical(3), parameters::SINE_FREQUENCY)
        .unwrap();
    let catalog = perty_engine::node::catalog();
    let declared = catalog
        .iter()
        .find(|kind| kind.id == NodeKindId::Sine)
        .unwrap()
        .parameters
        .iter()
        .find(|p| p.id == parameters::SINE_FREQUENCY)
        .unwrap();
    assert_eq!(&actual.declaration(), declared);
    assert_eq!(actual.script_initial(), None);
    assert_ne!(
        actual.declaration().default.as_f32(),
        123.0,
        "native discovery does not guess an IR base"
    );
    let (slot, active) = map
        .parameter(logical(u64::MAX), ParameterId::new(1))
        .unwrap();
    assert_eq!(slot, script);
    assert_eq!(active.declaration().name, "active");
    assert_eq!(
        active.declaration().default.as_f32().to_bits(),
        0.25_f32.to_bits()
    );
    assert_eq!(
        active.script_initial().unwrap().as_f32().to_bits(),
        0.125_f32.to_bits()
    );
    assert_eq!(
        active.declaration().law,
        ModulationLaw::PhysicalLinearAdditive
    );
    let ParameterUnit::ScriptScalar(range) = active.declaration().unit else {
        panic!("Script range missing")
    };
    assert_eq!(range.minimum(), -1.0);
    assert_eq!(range.maximum(), 2.0);
    assert_eq!(
        map.parameter(logical(u64::MAX), ParameterId::FIRST)
            .unwrap_err(),
        LogicalNodeMapError::MissingParameter {
            logical: logical(u64::MAX),
            parameter: ParameterId::FIRST
        },
    );
    assert!(
        graph
            .parameter_description(script, ParameterId::FIRST)
            .is_none()
    );
    assert_eq!(
        map.parameter(logical(99), ParameterId::FIRST).unwrap_err(),
        LogicalNodeMapError::UnmappedNode {
            logical: logical(99)
        },
    );
}

fn partitioned(plan: &CompiledPlan, events: &[PlanEvent], blocks: &[usize]) -> Vec<f32> {
    use perty_engine::{
        publish::PublicationArbiter,
        render::AudioBlockMut,
        schedule::{AdmittedCompiledStream, CompiledEventScheduler},
        stream::StreamControl,
        time::{SampleTime, StreamAnchor},
    };
    let layout = plan.channel_layout();
    let (mut control, mut renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let stream = AdmittedCompiledStream::admit(plan, events).unwrap();
    let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    let mut arbiter = PublicationArbiter::prepare(&common::profile(512, layout)).unwrap();
    let mut output = Vec::new();
    for frames in blocks {
        let mut samples = vec![0.0; frames * layout.channels()];
        scheduler
            .render(
                &mut renderer,
                &mut arbiter,
                AudioBlockMut::new(&mut samples, *frames, layout).unwrap(),
            )
            .unwrap();
        output.extend(samples);
    }
    output
}
fn module_binding(
    input: &perty_script::compile::SourceInput,
    source: LogicalScriptSource,
) -> LogicalScriptBinding {
    LogicalScriptBinding {
        input: input.clone(),
        source,
    }
}

#[test]
fn physical_parameter_layers_and_native_bases_render_after_compact_id_and_declaration_changes() {
    for [script_slot, native_slot] in [[10, 20], [79, 0]] {
        for read in [
            ParameterRead::Base,
            ParameterRead::Automated,
            ParameterRead::PreviousResolved,
        ] {
            let script_slot = NodeId::new(script_slot);
            let native_slot = NodeId::new(native_slot);
            let provider = knob(script_slot);
            let sources = GraphIr::builder()
                .script(provider.clone(), ExecutionScope::Global)
                .logical_node(native_slot, logical(3), sine(), ExecutionScope::Global)
                .build()
                .unwrap();
            let map = LogicalNodeMap::new(
                &sources,
                ChannelLayout::Mono,
                [(logical(u64::MAX), script_slot), (logical(3), native_slot)],
            )
            .unwrap();
            let prepared = PreparedScriptSource::audio(
                "src a = knob.out\nsrc b = native.out\nout = a + b",
                common::rate(48_000.0),
                ChannelLayout::Mono,
            )
            .unwrap();
            let bindings: Vec<_> = prepared
                .inputs()
                .iter()
                .map(|input| {
                    let perty_script::compile::SourceInput::Module { module, .. } = input else {
                        panic!("unexpected intrinsic")
                    };
                    let source = match module.as_str() {
                        "knob" => {
                            map.parameter_source(logical(u64::MAX), ParameterId::new(1), read)
                        }
                        "native" => map.parameter_source(
                            logical(3),
                            parameters::SINE_AMPLITUDE,
                            ParameterRead::Base,
                        ),
                        _ => panic!("unknown authored selector"),
                    }
                    .unwrap();
                    module_binding(input, source)
                })
                .collect();
            let consumer_slot = NodeId::new(100);
            let consumer = prepared
                .bind_with_logical(&mut identity(consumer_slot, 4), &[], &bindings)
                .unwrap();
            let out = NodeId::new(101);
            let graph = GraphIr::builder()
                .logical_node(native_slot, logical(3), sine(), ExecutionScope::Global)
                .script(consumer, ExecutionScope::Global)
                .script(provider, ExecutionScope::Global)
                .node(out, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (consumer_slot, PortId::FIRST),
                    (out, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .unwrap();
            let plan = common::admit(&graph, common::profile(512, ChannelLayout::Mono));
            let events = [PlanEvent::new(
                PlanPosition::new(64),
                CompiledPayload::SetParameter {
                    slot: plan
                        .resolve_parameter(script_slot, ParameterId::new(1))
                        .unwrap(),
                    value: ParameterValue::new(0.75).unwrap(),
                },
            )];
            let expected: Vec<_> = (0..256)
                .map(|frame| {
                    if frame < 64 {
                        return 0.0_f32;
                    }
                    let changed = match read {
                        ParameterRead::Base => false,
                        ParameterRead::Automated => frame >= 128,
                        ParameterRead::PreviousResolved => frame >= 192,
                    };
                    if changed { 1.0 } else { 0.375 }
                })
                .collect();
            for blocks in [vec![256], vec![7, 59, 1, 128, 61], vec![1; 256]] {
                assert_eq!(partitioned(&plan, &events, &blocks), expected, "{read:?}");
            }
        }
    }
}

#[test]
fn resolved_control_and_asymmetric_audio_channels_execute_at_their_declared_cadences() {
    let control_slot = NodeId::new(10);
    let audio_slot = NodeId::new(20);
    let control = identity(control_slot, 1)
        .compile_control("out = 0.125", common::rate(48_000.0), &[])
        .unwrap();
    let audio = identity(audio_slot, 2)
        .compile_audio(
            "out.left = accum(0.0009765625)\nout.right = -accum(0.0009765625)",
            common::rate(48_000.0),
            ChannelLayout::Stereo,
            &[],
        )
        .unwrap();
    let sources = GraphIr::builder()
        .script(control.clone(), ExecutionScope::Global)
        .script(audio.clone(), ExecutionScope::Global)
        .build()
        .unwrap();
    let map = LogicalNodeMap::new(
        &sources,
        ChannelLayout::Stereo,
        [(logical(1), control_slot), (logical(2), audio_slot)],
    )
    .unwrap();
    let prepared = PreparedScriptSource::audio(
        "src c = control.out\nsrc l = left.out\nsrc r = right.out\nout.left = l + c\nout.right = r - c", common::rate(48_000.0), ChannelLayout::Stereo,
    ).unwrap();
    let bindings: Vec<_> = prepared
        .inputs()
        .iter()
        .map(|input| {
            let perty_script::compile::SourceInput::Module { module, .. } = input else {
                panic!("unexpected intrinsic")
            };
            let source = match module.as_str() {
                "control" => map.control_source(logical(1), PortId::FIRST),
                "left" => map.audio_source(
                    logical(2),
                    PortId::FIRST,
                    ChannelLayout::Stereo,
                    ScriptChannel::Left,
                ),
                "right" => map.audio_source(
                    logical(2),
                    PortId::FIRST,
                    ChannelLayout::Stereo,
                    ScriptChannel::Right,
                ),
                _ => panic!("unknown authored selector"),
            }
            .unwrap();
            module_binding(input, source)
        })
        .collect();
    let consumer_slot = NodeId::new(30);
    let consumer = prepared
        .bind_with_logical(&mut identity(consumer_slot, 3), &[], &bindings)
        .unwrap();
    let out = NodeId::new(40);
    let graph = GraphIr::builder()
        .script(consumer, ExecutionScope::Global)
        .script(audio, ExecutionScope::Global)
        .script(control, ExecutionScope::Global)
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (consumer_slot, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let plan = common::admit(&graph, common::profile(512, ChannelLayout::Stereo));
    let expected: Vec<_> = (0..256_u16)
        .flat_map(|frame| {
            if frame < 64 {
                [0.0, 0.0]
            } else {
                let value = f32::from(frame - 64 + 1) / 1024.0 + 0.125;
                [value, -value]
            }
        })
        .collect();
    for blocks in [vec![256], vec![7, 59, 1, 128, 61], vec![1; 256]] {
        assert_eq!(partitioned(&plan, &[], &blocks), expected);
    }
}

#[test]
fn physical_providers_refuse_bad_channel_layout_domain_and_retired_parameter() {
    let slot = NodeId::new(10);
    let graph = GraphIr::builder()
        .logical_node(
            slot,
            logical(1),
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .build()
        .unwrap();
    let map = LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(1), slot)]).unwrap();
    assert_eq!(
        map.audio_source(
            logical(1),
            PortId::FIRST,
            ChannelLayout::Mono,
            ScriptChannel::Right
        )
        .unwrap_err(),
        LogicalNodeMapError::AudioChannel {
            logical: logical(1),
            layout: ChannelLayout::Mono,
            channel: ScriptChannel::Right
        }
    );
    assert!(matches!(
        map.audio_source(
            logical(1),
            PortId::FIRST,
            ChannelLayout::Stereo,
            ScriptChannel::Left
        ),
        Err(LogicalNodeMapError::OutputMismatch { .. })
    ));
    assert!(matches!(
        map.control_source(logical(1), PortId::FIRST),
        Err(LogicalNodeMapError::OutputMismatch { .. })
    ));
    assert_eq!(
        map.parameter_source(logical(1), ParameterId::FIRST, ParameterRead::Base)
            .unwrap_err(),
        LogicalNodeMapError::MissingParameter {
            logical: logical(1),
            parameter: ParameterId::FIRST
        }
    );
    let graph = GraphIr::builder()
        .script(knob(slot), ExecutionScope::Global)
        .build()
        .unwrap();
    let map =
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(u64::MAX), slot)]).unwrap();
    assert_eq!(
        map.parameter_source(logical(u64::MAX), ParameterId::FIRST, ParameterRead::Base)
            .unwrap_err(),
        LogicalNodeMapError::MissingParameter {
            logical: logical(u64::MAX),
            parameter: ParameterId::FIRST
        }
    );
}

#[test]
fn source_resolution_preserves_whole_graph_scope_refusal_and_source_span() {
    use perty_engine::{diagnostics::CompileError, script::ScriptBindingFault};
    let slot = NodeId::new(10);
    let provider = knob(slot);
    let graph = GraphIr::builder()
        .script(provider.clone(), ExecutionScope::Voice)
        .build()
        .unwrap();
    let map =
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(u64::MAX), slot)]).unwrap();
    let prepared = PreparedScriptSource::audio(
        "src a = knob.out\nout = a",
        common::rate(48_000.0),
        ChannelLayout::Mono,
    )
    .unwrap();
    let source = map
        .parameter_source(logical(u64::MAX), ParameterId::new(1), ParameterRead::Base)
        .unwrap();
    let consumer = prepared
        .clone()
        .bind_with_logical(
            &mut identity(NodeId::new(20), 1),
            &[],
            &[module_binding(&prepared.inputs()[0], source)],
        )
        .unwrap();
    let graph = GraphIr::builder()
        .script(provider, ExecutionScope::Voice)
        .script(consumer, ExecutionScope::Global)
        .node(NodeId::new(30), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(20), PortId::FIRST),
            (NodeId::new(30), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let error = common::refuse(&graph, common::profile(512, ChannelLayout::Mono));
    assert!(
        matches!(error, CompileError::ScriptBinding { reason: ScriptBindingFault::Scope { source_node }, span, .. } if source_node == slot && span.start > 0 && span.end > span.start)
    );
}

#[test]
fn final_admission_rejects_compatible_slot_substitution_for_each_logical_source_kind() {
    use perty_engine::{diagnostics::CompileError, script::ScriptBindingFault};
    #[derive(Clone, Copy)]
    enum ProviderKind {
        NativeParameter,
        Control,
        Audio,
        ScriptParameter,
    }
    use ProviderKind::{Audio, Control, NativeParameter, ScriptParameter};
    let slot = NodeId::new(10);
    for source_kind in [NativeParameter, Control, Audio, ScriptParameter] {
        let (source_graph, expected) = match source_kind {
            NativeParameter => (
                GraphIr::builder()
                    .logical_node(slot, logical(3), sine(), ExecutionScope::Global)
                    .build()
                    .unwrap(),
                logical(3),
            ),
            Control => (
                GraphIr::builder()
                    .script(
                        identity(slot, 3)
                            .compile_control("out = 0.125", common::rate(48_000.0), &[])
                            .unwrap(),
                        ExecutionScope::Global,
                    )
                    .build()
                    .unwrap(),
                logical(3),
            ),
            Audio => (
                GraphIr::builder()
                    .logical_node(
                        slot,
                        logical(3),
                        IrNodeKind::Constant {
                            level: Amplitude::UNITY,
                        },
                        ExecutionScope::Global,
                    )
                    .build()
                    .unwrap(),
                logical(3),
            ),
            ScriptParameter => (
                GraphIr::builder()
                    .script(knob(slot), ExecutionScope::Global)
                    .build()
                    .unwrap(),
                logical(u64::MAX),
            ),
        };
        let map =
            LogicalNodeMap::new(&source_graph, ChannelLayout::Mono, [(expected, slot)]).unwrap();
        let source = match source_kind {
            NativeParameter => {
                map.parameter_source(expected, parameters::SINE_AMPLITUDE, ParameterRead::Base)
            }
            Control => map.control_source(expected, PortId::FIRST),
            Audio => map.audio_source(
                expected,
                PortId::FIRST,
                ChannelLayout::Mono,
                ScriptChannel::Left,
            ),
            ScriptParameter => {
                map.parameter_source(expected, ParameterId::new(1), ParameterRead::Base)
            }
        }
        .unwrap();
        let prepared = PreparedScriptSource::audio(
            "src x = native.out\nout = x",
            common::rate(48_000.0),
            ChannelLayout::Mono,
        )
        .unwrap();
        let consumer = prepared
            .clone()
            .bind_with_logical(
                &mut identity(NodeId::new(20), 99),
                &[],
                &[module_binding(&prepared.inputs()[0], source)],
            )
            .unwrap();
        for installed in [Some(logical(4)), None] {
            let kind = match source_kind {
                Control => IrNodeKind::Controller {
                    kind: perty_engine::controller::ControllerKind::ModWheel,
                },
                Audio => IrNodeKind::Constant {
                    level: Amplitude::new(0.75).unwrap(),
                },
                NativeParameter | ScriptParameter => sine(),
            };
            let mut builder = GraphIr::builder().script(consumer.clone(), ExecutionScope::Global);
            builder = match installed {
                Some(id) => builder.logical_node(slot, id, kind, ExecutionScope::Global),
                None => builder.node(slot, kind, ExecutionScope::Global),
            };
            let graph = builder
                .node(NodeId::new(30), IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NodeId::new(20), PortId::FIRST),
                    (NodeId::new(30), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .build()
                .unwrap();
            assert_eq!(graph.node(slot).unwrap().logical_identity(), installed);
            let error = common::refuse(&graph, common::profile(512, ChannelLayout::Mono));
            assert!(
                matches!(error, CompileError::ScriptBinding { reason: ScriptBindingFault::LogicalIdentity { source_node, expected: actual_expected }, span, .. }
                if source_node == slot && actual_expected == expected && span.start > 0 && span.end > span.start),
                "{error:?}"
            );
        }
    }
}

#[test]
fn installed_native_identity_is_required_and_final_census_rejects_all_authored_collisions() {
    use perty_engine::ir::IrError;
    let slot = NodeId::new(10);
    let graph = GraphIr::builder()
        .node(slot, sine(), ExecutionScope::Global)
        .build()
        .unwrap();
    let map = LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(3), slot)]).unwrap();
    assert_eq!(
        map.parameter_source(logical(3), parameters::SINE_AMPLITUDE, ParameterRead::Base)
            .unwrap_err(),
        LogicalNodeMapError::InstalledIdentity {
            logical: logical(3),
            slot,
            actual: None
        }
    );
    let graph = GraphIr::builder()
        .logical_node(slot, logical(3), sine(), ExecutionScope::Global)
        .build()
        .unwrap();
    assert!(
        matches!(LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(4), slot)]), Err(LogicalNodeMapError::InstalledIdentity { actual: Some(id), .. }) if id == logical(3))
    );
    let graph = GraphIr::builder()
        .logical_node(slot, logical(3), sine(), ExecutionScope::Global)
        .node(NodeId::new(20), sine(), ExecutionScope::Global)
        .build()
        .unwrap();
    assert_eq!(
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(3), NodeId::new(20))])
            .unwrap_err(),
        LogicalNodeMapError::InstalledSlotMismatch {
            logical: logical(3),
            slot: NodeId::new(20),
            actual: slot
        }
    );
    for script_second in [false, true] {
        let mut builder = GraphIr::builder().logical_node(
            slot,
            logical(u64::MAX),
            sine(),
            ExecutionScope::Global,
        );
        let second = NodeId::new(20);
        builder = if script_second {
            builder.script(knob(second), ExecutionScope::Global)
        } else {
            builder.logical_node(second, logical(u64::MAX), sine(), ExecutionScope::Global)
        };
        assert_eq!(
            builder.build().unwrap_err(),
            IrError::DuplicateLogicalNode {
                identity: logical(u64::MAX),
                first: slot,
                second
            }
        );
    }
}

#[test]
fn mixed_binding_failure_is_transactional_and_cannot_shadow_a_logical_claim() {
    use perty_engine::script::{ScriptBinding, ScriptSource};
    let slot = NodeId::new(10);
    let graph = GraphIr::builder()
        .logical_node(slot, logical(3), sine(), ExecutionScope::Global)
        .build()
        .unwrap();
    let map = LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(3), slot)]).unwrap();
    let source = map
        .parameter_source(logical(3), parameters::SINE_AMPLITUDE, ParameterRead::Base)
        .unwrap();
    let prepared = PreparedScriptSource::audio(
        "src x = native.out\nparam p = 0.25\nout = x + p",
        common::rate(48_000.0),
        ChannelLayout::Mono,
    )
    .unwrap();
    let input = prepared
        .inputs()
        .iter()
        .find(|input| matches!(input, perty_script::compile::SourceInput::Module { .. }))
        .unwrap()
        .clone();
    let logical = module_binding(&input, source);
    let numeric = ScriptBinding {
        input,
        source: ScriptSource::Constant(ParameterValue::new(0.75).unwrap()),
    };
    let mut id = ScriptIdentity::new(NodeId::new(20), ScriptStateId::new(7), ProjectSeed::new(8));
    let before = id.clone();
    let diagnostics = prepared
        .clone()
        .bind_with_logical(&mut id, &[numeric], std::slice::from_ref(&logical))
        .unwrap_err();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("duplicate source binding"))
    );
    assert_eq!(id, before);
    let unchecked = ScriptBinding {
        input: logical.input.clone(),
        source: ScriptSource::Parameter {
            node: slot,
            parameter: parameters::SINE_AMPLITUDE,
            read: ParameterRead::Base,
        },
    };
    let diagnostics = prepared
        .clone()
        .bind_with_logical(&mut id, &[unchecked], &[])
        .unwrap_err();
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.message.contains("checked logical binding") && diagnostic.span.start > 0
    }));
    assert_eq!(id, before);
    let program = prepared
        .bind_with_logical(&mut id, &[], &[logical])
        .unwrap();
    assert_eq!(program.parameters()[0].id, ParameterId::FIRST);
}

#[test]
fn the_same_identity_cannot_reinterpret_a_source_as_another_semantic_kind() {
    use perty_engine::{diagnostics::CompileError, node, script::ScriptBindingFault};
    let slot = NodeId::new(10);
    let provider = knob(slot);
    let graph = GraphIr::builder()
        .script(provider, ExecutionScope::Global)
        .build()
        .unwrap();
    let map =
        LogicalNodeMap::new(&graph, ChannelLayout::Mono, [(logical(u64::MAX), slot)]).unwrap();
    let source = map
        .parameter_source(logical(u64::MAX), ParameterId::new(1), ParameterRead::Base)
        .unwrap();
    let prepared = PreparedScriptSource::audio(
        "src x = native.out\nout = x",
        common::rate(48_000.0),
        ChannelLayout::Mono,
    )
    .unwrap();
    let consumer = prepared
        .clone()
        .bind_with_logical(
            &mut identity(NodeId::new(20), 99),
            &[],
            &[module_binding(&prepared.inputs()[0], source)],
        )
        .unwrap();
    let graph = GraphIr::builder()
        .script(consumer, ExecutionScope::Global)
        .logical_node(slot, logical(u64::MAX), sine(), ExecutionScope::Global)
        .node(NodeId::new(30), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(20), PortId::FIRST),
            (NodeId::new(30), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    assert_eq!(
        node::kind_id(graph.node(slot).unwrap().kind()),
        Some(NodeKindId::Sine)
    );
    assert!(
        graph
            .parameter_description(slot, ParameterId::new(1))
            .is_some()
    );
    assert!(
        matches!(common::refuse(&graph, common::profile(512, ChannelLayout::Mono)), CompileError::ScriptBinding {
        reason: ScriptBindingFault::LogicalKind { source_node, expected: NodeKindId::Script }, span, ..
    } if source_node == slot && span.start > 0 && span.end > span.start)
    );
}

#[test]
fn unchecked_bindings_preserve_all_latent_and_binding_diagnostics_without_mutation() {
    use perty_engine::script::{ScriptBinding, ScriptSource};
    let prepared = PreparedScriptSource::audio(
        "src x = native.out\nparam p = 0.25\nout.left = x + p\nout.right = p",
        common::rate(48_000.0),
        ChannelLayout::Mono,
    )
    .unwrap();
    let input = prepared
        .inputs()
        .iter()
        .find(|input| matches!(input, perty_script::compile::SourceInput::Module { .. }))
        .unwrap()
        .clone();
    let unchecked = ScriptBinding {
        input,
        source: ScriptSource::Parameter {
            node: NodeId::new(10),
            parameter: ParameterId::FIRST,
            read: ParameterRead::Base,
        },
    };
    let mut id = identity(NodeId::new(20), 99);
    let before = id.clone();
    let ordinary = prepared
        .clone()
        .bind(&mut id, std::slice::from_ref(&unchecked))
        .unwrap_err();
    assert_eq!(id, before);
    let diagnostics = prepared
        .bind_with_logical(&mut id, &[unchecked], &[])
        .unwrap_err();
    assert!(diagnostics.starts_with(&ordinary));
    assert_eq!(diagnostics.len(), ordinary.len() + 1);
    for message in [
        "does not read `out.right`",
        "no retained reservation",
        "checked logical binding",
    ] {
        assert!(
            diagnostics.iter().any(|d| d.message.contains(message)),
            "missing {message}: {diagnostics:?}"
        );
    }
    assert_eq!(id, before);
}

#[test]
fn unchecked_binding_refusal_also_keeps_warnings_from_a_successful_ordinary_bind() {
    use perty_engine::script::{ScriptBinding, ScriptSource};
    let prepared = PreparedScriptSource::audio(
        "arr t = [0.25]\nsrc x = native.out\nparam p = 0.125\nout = x + p + t[1]",
        common::rate(48_000.0),
        ChannelLayout::Mono,
    )
    .unwrap();
    let input = prepared
        .inputs()
        .iter()
        .find(|input| matches!(input, perty_script::compile::SourceInput::Module { .. }))
        .unwrap()
        .clone();
    let unchecked = ScriptBinding {
        input,
        source: ScriptSource::Parameter {
            node: NodeId::new(10),
            parameter: ParameterId::FIRST,
            read: ParameterRead::Base,
        },
    };
    let mut id = ScriptIdentity::new(NodeId::new(20), ScriptStateId::new(7), ProjectSeed::new(8));
    let before = id.clone();
    let ordinary = prepared
        .clone()
        .bind(&mut id.clone(), std::slice::from_ref(&unchecked))
        .unwrap();
    assert!(
        ordinary.warnings().iter().any(
            |diagnostic| !diagnostic.is_error() && diagnostic.message.contains("out of bounds")
        )
    );
    let diagnostics = prepared
        .bind_with_logical(&mut id, &[unchecked], &[])
        .unwrap_err();
    assert!(diagnostics.starts_with(ordinary.warnings()));
    assert_eq!(diagnostics.len(), ordinary.warnings().len() + 1);
    assert!(diagnostics.last().unwrap().is_error());
    assert_eq!(id, before);
}
