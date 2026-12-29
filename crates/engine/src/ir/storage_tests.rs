use super::*;
fn shape(nodes: usize, edges: usize, modulations: usize) -> IrStorageShape {
    IrStorageShape {
        nodes: IrStorageEntries::new(nodes),
        edges: IrStorageEntries::new(edges),
        modulations: IrStorageEntries::new(modulations),
        ..IrStorageShape::default()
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
