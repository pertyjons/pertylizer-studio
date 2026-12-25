use super::*;
fn shape(nodes: usize, edges: usize, modulations: usize) -> IrStorageShape {
    IrStorageShape {
        nodes: IrStorageEntries::new(nodes),
        edges: IrStorageEntries::new(edges),
        modulations: IrStorageEntries::new(modulations),
        ..IrStorageShape::default()
    }
}
fn same(new: Result<GraphIr, IrError>, old: Result<GraphIr, IrError>) {
    match (new, old) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a, b);
            for node in a.nodes() {
                assert_eq!(
                    a.prepass_modulation(node.id()),
                    b.prepass_modulation(node.id())
                );
            }
        }
        (Err(a), Err(b)) => assert_eq!(a, b),
        _ => panic!("IR storage changed acceptance"),
    }
}
#[test]
fn fixed_and_growing_ir_validation_match_original_duplicate_edge_and_prepass_families() {
    let mut state = 0xa43f_193du32;
    for case in 0..1000 {
        let n = case % 13;
        let mut new = GraphIr::builder_with_storage(shape(n, 25, 8)).unwrap();
        let mut grow = GraphIr::builder();
        let mut old = GraphIr::builder();
        for _ in 0..n {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let id = NodeId::new(state % 16);
            let kind = if state & 31 == 0 {
                IrNodeKind::Output
            } else {
                IrNodeKind::Silence
            };
            new = new.node(id, kind, ExecutionScope::Global);
            grow = grow.node(id, kind, ExecutionScope::Global);
            old = old.node_original(id, kind, ExecutionScope::Global);
        }
        for _ in 0..case % 25 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a = NodeId::new(state % 16);
            let b = NodeId::new((state >> 8) % 16);
            new = new.connect((a, PortId::FIRST), (b, PortId::FIRST), SignalDomain::Audio);
            grow = grow.connect((a, PortId::FIRST), (b, PortId::FIRST), SignalDomain::Audio);
            old = old.connect_original((a, PortId::FIRST), (b, PortId::FIRST), SignalDomain::Audio);
        }
        for _ in 0..case % 8 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a = (NodeId::new(state % 16), PortId::FIRST);
            let b = (NodeId::new((state >> 8) % 16), ParameterId::FIRST);
            let depth = ModulationDepth::new(ModulationUnit::Semitones, 1.0).unwrap();
            new = new.modulate(a, b, depth);
            grow = grow.modulate(a, b, depth);
            old = old.modulate_original(a, b, depth);
        }
        let expected = old.build_original();
        same(new.build(), expected.clone());
        same(grow.build(), expected);
    }
    // Guaranteed successful cycles, duplicate cables and two competing modulation roots.
    for count in 1..40 {
        let mut new = GraphIr::builder_with_storage(shape(count, count * 2, 2)).unwrap();
        let mut old = GraphIr::builder();
        for i in 0..count {
            let id = NodeId::new(u32::try_from(i).unwrap());
            new = new.node(id, IrNodeKind::Silence, ExecutionScope::Global);
            old = old.node_original(id, IrNodeKind::Silence, ExecutionScope::Global);
        }
        for i in 0..count {
            for _ in 0..2 {
                let a = (NodeId::new(u32::try_from(i).unwrap()), PortId::FIRST);
                let b = (
                    NodeId::new(u32::try_from((i + 1) % count).unwrap()),
                    PortId::FIRST,
                );
                new = new.connect(a, b, SignalDomain::Audio);
                old = old.connect_original(a, b, SignalDomain::Audio);
            }
        }
        for source in [count - 1, 0] {
            let a = (NodeId::new(u32::try_from(source).unwrap()), PortId::FIRST);
            let b = (NodeId::new(0), ParameterId::FIRST);
            let d = ModulationDepth::new(ModulationUnit::Semitones, 1.0).unwrap();
            new = new.modulate(a, b, d);
            old = old.modulate_original(a, b, d);
        }
        same(new.build(), old.build_original());
    }
}
fn program(node: u32, canonical: u64) -> crate::script::ScriptProgram {
    use crate::{
        logical::{LogicalNodeIdentity, ProjectNamespace},
        script::{CanonicalScriptIdentity, ProjectSeed, ScriptIdentity, ScriptStateId},
    };
    let mut id = ScriptIdentity::new_canonical(
        NodeId::new(node),
        CanonicalScriptIdentity::new(
            LogicalNodeIdentity::new(ProjectNamespace::from_bytes([17; 16]), canonical).unwrap(),
            ScriptStateId::new(1),
        )
        .unwrap(),
        ProjectSeed::new(7),
    );
    id.compile_control(
        "out = 1",
        crate::quantities::SampleRate::new(48_000.0).unwrap(),
        &[],
    )
    .unwrap()
}
#[test]
fn identity_pass_priority_and_script_work_normalization_match_parent() {
    use crate::logical::{
        DerivedNodeIdentity, DerivedNodeRole, LogicalNodeIdentity, LogicalPatchIdentity,
        ProjectNamespace,
    };
    let ns = ProjectNamespace::from_bytes([17; 16]);
    for duplicate in 0..5 {
        let mut new = GraphIr::builder_with_storage(IrStorageShape {
            nodes: IrStorageEntries::new(8),
            scripts: IrStorageEntries::new(2),
            declared_programs: IrStorageEntries::new(3),
            ..IrStorageShape::default()
        })
        .unwrap();
        let mut old = GraphIr::builder();
        let a = program(20, 50);
        let b = program(21, if duplicate == 0 { 50 } else { 51 });
        new = new
            .script(a.clone(), ExecutionScope::Voice)
            .script(b.clone(), ExecutionScope::Global);
        old = old
            .script_original(a, ExecutionScope::Voice)
            .script_original(b, ExecutionScope::Global);
        for i in 0..6 {
            let id = NodeId::new(i);
            let logical = LogicalNodeIdentity::new(
                ns,
                if (duplicate == 1 && i == 3) || (duplicate == 3 && i == 4) {
                    1
                } else {
                    u64::from(i) + 1
                },
            )
            .unwrap();
            let derived = DerivedNodeIdentity::new(DerivedNodeRole::PatchOutputTrim {
                owner: LogicalPatchIdentity::new(
                    ns,
                    if (duplicate == 2 || duplicate == 3) && i == 5 {
                        2
                    } else {
                        u64::from(i) + 1
                    },
                )
                .unwrap(),
            })
            .unwrap();
            if i % 2 == 0 || duplicate == 1 {
                new = new.logical_node(id, logical, IrNodeKind::Silence, ExecutionScope::Global);
                old = old.logical_node_original(
                    id,
                    logical,
                    IrNodeKind::Silence,
                    ExecutionScope::Global,
                );
            } else {
                new = new.derived_node(id, derived, IrNodeKind::Silence, ExecutionScope::Global);
                old = old.derived_node_original(
                    id,
                    derived,
                    IrNodeKind::Silence,
                    ExecutionScope::Global,
                );
            }
        }
        let decl = PlanDeclarations {
            programs: vec![
                program(30, 60).work(),
                program(20, 50).work(),
                program(20, 50).work(),
            ],
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: EventCount::NONE,
            }],
            ..PlanDeclarations::default()
        };
        same(
            new.declaring(decl.clone()).build(),
            old.declaring_original(decl).build_original(),
        );
    }
}
#[test]
fn fixed_builder_first_resource_failure_cannot_be_cleared_or_publish_partial_ir() {
    let builder = GraphIr::builder_with_storage(IrStorageShape::default())
        .unwrap()
        .node(NodeId::FIRST, IrNodeKind::Silence, ExecutionScope::Global)
        .declaring(PlanDeclarations::default())
        .connect(
            (NodeId::FIRST, PortId::FIRST),
            (NodeId::FIRST, PortId::FIRST),
            SignalDomain::Audio,
        );
    assert_eq!(
        builder.build(),
        Err(IrError::Storage(IrStorageError::Capacity("builder nodes")))
    );
    let overflow = IrStorageShape {
        nodes: IrStorageEntries::new(usize::MAX),
        ..IrStorageShape::default()
    };
    assert!(matches!(
        GraphIr::builder_with_storage(overflow),
        Err(IrStorageError::Layout)
    ));
    let quote = IrStorageQuote::for_shape(shape(2, 2, 1));
    assert!(quote.is_ok());
}
#[test]
fn every_nonempty_workspace_reservation_refuses_and_destroys_partial_owners() {
    let q = IrStorageShape {
        nodes: IrStorageEntries::new(2),
        edges: IrStorageEntries::new(1),
        modulations: IrStorageEntries::new(1),
        scripts: IrStorageEntries::new(1),
        declared_programs: IrStorageEntries::new(1),
        ..IrStorageShape::default()
    };
    for after in 0..9 {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert!(matches!(
                    storage::faults::after(after, || storage::Workspace::new(q)),
                    Err(IrStorageError::Allocation(_))
                ));
            }),
            u64::try_from(after * 2).unwrap()
        );
    }
    let q = IrStorageShape {
        nodes: IrStorageEntries::new(1),
        edges: IrStorageEntries::new(1),
        tunings: IrStorageEntries::new(1),
        samples: IrStorageEntries::new(1),
        maps: IrStorageEntries::new(1),
        modulations: IrStorageEntries::new(1),
        scripts: IrStorageEntries::new(1),
        declared_programs: IrStorageEntries::new(1),
    };
    for after in 0..7 {
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert!(matches!(
                    storage::faults::after(after, || GraphIr::builder_with_storage(q)),
                    Err(IrStorageError::Allocation(_))
                ));
            }),
            u64::try_from(after * 2).unwrap()
        );
    }
    for after in 0..9 {
        let builder = GraphIr::builder_with_storage(q).unwrap();
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                assert!(matches!(
                    storage::faults::after(after, || builder.build()),
                    Err(IrError::Storage(IrStorageError::Allocation(_)))
                ));
            }),
            u64::try_from(after * 2 + 7).unwrap()
        );
    }
}
#[test]
fn tuning_sample_and_map_ownership_and_validation_match_original() {
    use crate::{
        quantities::{ChannelLayout, MidiNote, SampleRate},
        sample::{PlaybackRegion, SampleFrame, SampleRef, SampleZone},
    };
    let tuning = PreparedTuning::from_frequencies([crate::quantities::Hertz::A4; 128]).unwrap();
    for case in 0..4 {
        let sample = PreparedSample::prepare(
            vec![0.25; 32],
            ChannelLayout::Mono,
            SampleRate::new(48_000.0).unwrap(),
        )
        .unwrap();
        let zone = SampleZone::new(
            SampleRef::new(0),
            MidiNote::new(60).unwrap(),
            PlaybackRegion::new(
                SampleFrame::new(0),
                SampleFrame::new(if case == 2 { 64 } else { 32 }),
            )
            .unwrap(),
        );
        let map = SampleMap::new(vec![zone]);
        let mut new = GraphIr::builder_with_storage(IrStorageShape {
            nodes: IrStorageEntries::new(1),
            tunings: IrStorageEntries::new(2),
            samples: IrStorageEntries::new(1),
            maps: IrStorageEntries::new(1),
            ..IrStorageShape::default()
        })
        .unwrap()
        .tuning(ExecutionScope::Global, tuning.clone());
        let mut old = GraphIr::builder().tuning_original(ExecutionScope::Global, tuning.clone());
        if case == 3 {
            new = new.tuning(ExecutionScope::Global, tuning.clone());
            old = old.tuning_original(ExecutionScope::Global, tuning.clone());
        }
        if case != 1 {
            new = new.sample(sample.clone());
            old = old.sample_original(sample);
        }
        new = new.sample_map(map.clone());
        old = old.sample_map_original(map);
        same(new.build(), old.build_original());
    }
}
#[test]
fn real_reservation_guard_rejects_excess_nonempty_allocator_and_full_results() {
    let error = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert!(matches!(
        storage::reserve_with::<u64>(1, "allocation", |_, _| Err(error)),
        Err(IrStorageError::Allocation("allocation"))
    ));
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| assert!(matches!(
            storage::reserve_with::<u64>(1, "excess", |out, n| out.try_reserve_exact(n + 1)),
            Err(IrStorageError::Capacity("excess"))
        ))),
        2
    );
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| assert!(matches!(
            storage::reserve_with::<u64>(1, "nonempty", |out, n| {
                out.try_reserve_exact(n)?;
                out.push(7);
                Ok(())
            }),
            Err(IrStorageError::Capacity("nonempty"))
        ))),
        2
    );
    let mut out = storage::reserve(1, "fill").unwrap();
    storage::push(&mut out, 1u64, "fill").unwrap();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| assert_eq!(
            storage::push(&mut out, 2, "fill"),
            Err(IrStorageError::Capacity("fill"))
        )),
        0
    );
    assert_eq!(out, [1]);
}
