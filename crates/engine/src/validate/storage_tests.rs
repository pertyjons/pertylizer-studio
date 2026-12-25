use super::*;
use crate::{
    ir::{
        AuthoredSourceDeclaration, BusTag, ChannelTag, ModulationDepth, ModulationUnit,
        NoteProducerDeclaration, PlanDeclarations,
    },
    quantities::{Amplitude, Gain, HeldNoteCount, Hertz, SampleRate},
    script::{ProjectSeed, ScriptIdentity, ScriptStateId},
};
fn gain() -> IrNodeKind {
    IrNodeKind::Gain {
        factor: Gain::new(1.0).unwrap(),
    }
}
fn same(ir: &GraphIr, layout: ChannelLayout) {
    assert_eq!(
        validate(ir, layout),
        storage_original::validate_original(ir, layout)
    );
}
fn rich() -> GraphIr {
    let program = ScriptIdentity::new(NodeId::new(3), ScriptStateId::new(11), ProjectSeed::new(12))
        .compile_control("out = 0.25", SampleRate::new(48_000.0).unwrap(), &[])
        .unwrap();
    GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).unwrap(),
                amplitude: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Amplifier,
            ExecutionScope::Global,
        )
        .script(program, ExecutionScope::Global)
        .node(NodeId::new(4), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .modulate(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(1), crate::ir::parameters::SINE_AMPLITUDE),
            ModulationDepth::new(ModulationUnit::Decibels, 1.0).unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: EventCount::measured(2),
            }],
            authored_sources: vec![AuthoredSourceDeclaration {
                producer: crate::identity::ProducerId::new(0),
                destination_occupancy: EventCount::measured(1),
                retained_future: EventCount::measured(1),
                simultaneous_holds: EventCount::measured(1),
            }],
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap()
}
#[test]
fn complete_validation_matches_parent_on_generated_ports_fan_in_cycles_and_identity_orders() {
    let mut state = 0x9d13_37b5_u32;
    for case in 0..600 {
        let n = case % 12 + 1;
        let mut builder = GraphIr::builder();
        for position in 0..n {
            let i = if case % 2 == 0 {
                position
            } else {
                n - 1 - position
            };
            let kind = match (i + case) % 5 {
                0 => IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                1 => IrNodeKind::Output,
                2 => IrNodeKind::StereoMonitor,
                _ => gain(),
            };
            builder = builder.node(
                NodeId::new(u32::try_from(i * 7 + 11).unwrap()),
                kind,
                ExecutionScope::Global,
            );
        }
        for _ in 0..case % 20 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let from = (usize::try_from(state).unwrap() % n) * 7 + 11;
            let to = (usize::try_from(state >> 8).unwrap() % n) * 7 + 11;
            if ((from - 11) / 7 + case) % 5 == 1 {
                continue;
            }
            builder = builder.connect(
                (
                    NodeId::new(u32::try_from(from).unwrap()),
                    PortId::new(u16::try_from((state >> 16) % 3).unwrap()),
                ),
                (NodeId::new(u32::try_from(to).unwrap()), PortId::FIRST),
                if state & 8 == 0 {
                    SignalDomain::Control
                } else {
                    SignalDomain::Audio
                },
            );
        }
        let ir = builder.build().unwrap();
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            same(&ir, layout);
        }
    }
    for n in 1..40 {
        for reversed in [false, true] {
            for close in [false, true] {
                let mut builder = GraphIr::builder();
                for position in 0..n {
                    let i = if reversed { n - 1 - position } else { position };
                    builder = builder.node(NodeId::new(i * 7 + 11), gain(), ExecutionScope::Global);
                }
                builder =
                    builder.node(NodeId::new(500), IrNodeKind::Output, ExecutionScope::Global);
                let mut edges: Vec<_> = (1..n).map(|i| (i - 1, i)).collect();
                if close {
                    edges.push((n - 1, 0));
                }
                if reversed {
                    edges.reverse();
                }
                for (a, b) in edges {
                    builder = builder.connect(
                        (NodeId::new(a * 7 + 11), PortId::FIRST),
                        (NodeId::new(b * 7 + 11), PortId::FIRST),
                        SignalDomain::Audio,
                    );
                }
                if !close {
                    builder = builder.connect(
                        (NodeId::new((n - 1) * 7 + 11), PortId::FIRST),
                        (NodeId::new(500), PortId::FIRST),
                        SignalDomain::Audio,
                    );
                }
                let ir = builder.build().unwrap();
                same(&ir, ChannelLayout::Stereo);
                assert_eq!(validate(&ir, ChannelLayout::Stereo).is_ok(), !close);
            }
        }
    }
}
#[test]
fn mixer_scope_send_first_source_and_producer_passes_match_original() {
    let channel = IrNodeKind::Channel {
        fader: Amplitude::UNITY,
        pan: crate::controller::BipolarValue::new(0.0).unwrap(),
        muted: false,
    };
    let ch = ExecutionScope::Channel(ChannelTag::new(2));
    let bus = ExecutionScope::Bus(BusTag::new(3));
    for case in 0..10 {
        for reversed in [false, true] {
            let mut nodes = vec![
                (
                    1,
                    IrNodeKind::Constant {
                        level: Amplitude::UNITY,
                    },
                    ExecutionScope::Global,
                ),
                (2, if case == 4 { gain() } else { channel }, ch),
                (
                    3,
                    IrNodeKind::Send {
                        level: Amplitude::UNITY,
                        muted: false,
                    },
                    if case == 7 {
                        ExecutionScope::Global
                    } else {
                        ch
                    },
                ),
                (
                    4,
                    IrNodeKind::Mix,
                    if case == 3 {
                        ExecutionScope::Bus(BusTag::new(1))
                    } else {
                        bus
                    },
                ),
                (5, channel, bus),
                (6, IrNodeKind::Output, ExecutionScope::Global),
            ];
            if case == 1 {
                nodes.push((7, channel, ch));
            }
            if case == 2 {
                nodes.push((8, IrNodeKind::Mix, bus));
            }
            if case == 5 {
                nodes.push((
                    9,
                    IrNodeKind::Constant {
                        level: Amplitude::UNITY,
                    },
                    ExecutionScope::Global,
                ));
            }
            if case == 8 {
                nodes.push((10, IrNodeKind::Output, ExecutionScope::Global));
            }
            if case == 9 {
                nodes.push((11, channel, ExecutionScope::Voice));
            }
            if reversed {
                nodes.reverse();
            }
            let mut builder = GraphIr::builder();
            for (id, kind, scope) in nodes {
                builder = builder.node(NodeId::new(id), kind, scope);
            }
            let mut edges = vec![(1, 2), (1, 3), (3, 4), (4, 5), (5, 6)];
            if case == 5 {
                edges.push((9, 3));
            }
            if case == 6 {
                edges.push((3, 4));
            }
            if reversed {
                edges.reverse();
            }
            for (a, b) in edges {
                builder = builder.connect(
                    (NodeId::new(a), PortId::FIRST),
                    (NodeId::new(b), PortId::FIRST),
                    SignalDomain::Audio,
                );
            }
            let ir = builder.build().unwrap();
            same(&ir, ChannelLayout::Stereo);
            if case == 0 {
                assert!(validate(&ir, ChannelLayout::Stereo).is_ok());
            }
        }
    }
    for case in 0..120 {
        let producers = (0..case % 5)
            .map(|i| NoteProducerDeclaration {
                compiled: (case + i) % 4 == 0,
                simultaneous_notes: HeldNoteCount::measured(u32::try_from((case + i) % 7).unwrap()),
                simultaneous_holds: EventCount::measured(
                    u32::try_from((case + i * 2) % 8).unwrap(),
                ),
            })
            .collect();
        let sources = (0..case % 7)
            .map(|i| AuthoredSourceDeclaration {
                producer: crate::identity::ProducerId::new(u16::try_from((case + i) % 6).unwrap()),
                destination_occupancy: EventCount::NONE,
                retained_future: EventCount::NONE,
                simultaneous_holds: EventCount::measured(u32::try_from(i % 4).unwrap()),
            })
            .collect();
        let ir = GraphIr::builder()
            .declaring(PlanDeclarations {
                note_producers: producers,
                authored_sources: sources,
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap();
        same(&ir, ChannelLayout::Mono);
    }
}
#[test]
fn modulation_cycles_and_explicit_feedback_keep_original_closing_diagnostics() {
    for reversed in [false, true] {
        let mut builder = GraphIr::builder();
        for id in [1, 2, 3] {
            let program = ScriptIdentity::new(
                NodeId::new(id),
                ScriptStateId::new(u64::from(id)),
                ProjectSeed::new(12),
            )
            .compile_control(
                "param p = 0.25 [0,1]\nout = p",
                SampleRate::new(48_000.0).unwrap(),
                &[],
            )
            .unwrap();
            builder = builder.script(program, ExecutionScope::Global);
        }
        let mut mods = vec![(1, 2), (1, 3), (2, 1), (3, 1)];
        if reversed {
            mods.reverse();
        }
        for (a, b) in mods {
            builder = builder.modulate(
                (NodeId::new(a), PortId::FIRST),
                (NodeId::new(b), crate::ir::ParameterId::FIRST),
                ModulationDepth::new(ModulationUnit::Physical, 1.0).unwrap(),
            );
        }
        let ir = builder.build().unwrap();
        same(&ir, ChannelLayout::Mono);
        assert!(matches!(
            validate(&ir, ChannelLayout::Mono),
            Err(CompileError::ModulationCycle { .. })
        ));
    }
    for feedback in [false, true] {
        let ir = GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Trim {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(
                NodeId::new(2),
                if feedback {
                    IrNodeKind::FeedbackDelay
                } else {
                    IrNodeKind::Trim {
                        level: Amplitude::UNITY,
                    }
                },
                ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(2), PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (NodeId::new(2), PortId::FIRST),
                (NodeId::new(1), PortId::FIRST),
                SignalDomain::Audio,
            )
            .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(3), PortId::FIRST),
                SignalDomain::Audio,
            )
            .declaring(PlanDeclarations {
                compensation: crate::latency::CompensationPolicy::Decline,
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap();
        same(&ir, ChannelLayout::Stereo);
        assert_eq!(validate(&ir, ChannelLayout::Stereo).is_ok(), feedback);
    }
}
#[test]
fn all_fifteen_reservations_release_backing_and_typed_failure_keeps_compiler_report() {
    let ir = rich();
    same(&ir, ChannelLayout::Mono);
    assert!(validate(&ir, ChannelLayout::Mono).is_ok());
    for after in 0..15 {
        let events = crate::tests::render_allocation::count_allocs(|| {
            assert!(matches!(
                storage::faults::after(after, || validate(&ir, ChannelLayout::Mono)),
                Err(CompileError::ValidationStorage(
                    ValidationStorageError::Allocation(_)
                ))
            ));
        });
        assert_eq!(events, u64::try_from(after * 2).unwrap(), "failure {after}");
    }
    let events = crate::tests::render_allocation::count_allocs(|| {
        let _validated = storage::faults::after(15, || validate(&ir, ChannelLayout::Mono)).unwrap();
    });
    assert_eq!(events, 30);
    let profile = crate::profile::HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        crate::time::FrameCount::new(256),
        ChannelLayout::Mono,
    )
    .unwrap();
    let outcome = storage::faults::after(0, || {
        crate::compile::compile(&ir, &crate::compile::RenderConfig::new(profile))
    });
    assert!(outcome.report().arena_is_estimated());
    assert!(matches!(
        outcome.plan(),
        Err(CompileError::ValidationStorage(
            ValidationStorageError::Allocation("authored holds")
        ))
    ));
}
#[test]
fn quote_and_fixed_array_guards_are_nonallocating_and_do_not_accept_wrong_grants() {
    let ir = rich();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            let _quote = ValidationStorageQuote::for_graph(&ir).unwrap();
        }),
        0
    );
    assert!(
        ValidationStorageQuote::for_shape(ValidationStorageShape {
            nodes: ValidationEntries::new(usize::MAX),
            ..ValidationStorageShape::default()
        })
        .is_err()
    );
    for nonempty in [false, true] {
        let events = crate::tests::render_allocation::count_allocs(|| {
            assert!(matches!(
                storage::reserve_with::<u64>(1, "grant", |out, n| {
                    out.try_reserve_exact(n + 1)?;
                    if nonempty {
                        out.push(1);
                    }
                    Ok(())
                }),
                Err(ValidationStorageError::Capacity("grant"))
            ));
        });
        assert_eq!(events, 2);
    }
    let mut full = storage::reserve(1, "full").unwrap();
    storage::push(&mut full, 1_u64, "full").unwrap();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert!(matches!(
                storage::push(&mut full, 2, "full"),
                Err(ValidationStorageError::Capacity("full"))
            ));
        }),
        0
    );
    assert_eq!(full, [1]);
}

#[test]
fn actual_script_binding_cycles_keep_original_span_and_stack_segment() {
    use crate::script::{ScriptBinding, ScriptSource};
    for reversed in [false, true] {
        let mut programs = Vec::new();
        for (id, source) in [(10, 20), (20, 10), (30, 20)] {
            let mut identity = ScriptIdentity::new(
                NodeId::new(id),
                ScriptStateId::new(u64::from(id)),
                ProjectSeed::new(12),
            );
            programs.push(
                identity
                    .compile_control(
                        "src x = input.out\nout = x",
                        SampleRate::new(48_000.0).unwrap(),
                        &[ScriptBinding {
                            input: perty_script::compile::SourceInput::Module {
                                module: "input".into(),
                                instance: 1,
                                member: "out".into(),
                            },
                            source: ScriptSource::Signal {
                                node: NodeId::new(source),
                                port: PortId::FIRST,
                            },
                        }],
                    )
                    .unwrap(),
            );
        }
        if reversed {
            programs.reverse();
        }
        let mut builder = GraphIr::builder();
        for program in programs {
            builder = builder.script(program, ExecutionScope::Global);
        }
        let ir = builder.build().unwrap();
        same(&ir, ChannelLayout::Mono);
        assert!(matches!(
            validate(&ir, ChannelLayout::Mono),
            Err(CompileError::ScriptBinding {
                reason: crate::script::ScriptBindingFault::Cycle { .. },
                ..
            })
        ));
    }
}
