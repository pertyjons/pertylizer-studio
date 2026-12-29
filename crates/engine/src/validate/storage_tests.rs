use super::*;
use crate::{
    ir::{
        AuthoredSourceDeclaration, ModulationDepth, ModulationUnit, NoteProducerDeclaration,
        PlanDeclarations,
    },
    quantities::{Amplitude, HeldNoteCount, Hertz, SampleRate},
    script::{ProjectSeed, ScriptIdentity, ScriptStateId},
};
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
        assert_eq!(validate(&ir, ChannelLayout::Stereo).is_ok(), feedback);
    }
}
#[test]
fn all_fifteen_reservations_release_backing_and_typed_failure_keeps_compiler_report() {
    let ir = rich();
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
        assert!(matches!(
            validate(&ir, ChannelLayout::Mono),
            Err(CompileError::ScriptBinding {
                reason: crate::script::ScriptBindingFault::Cycle { .. },
                ..
            })
        ));
    }
}
