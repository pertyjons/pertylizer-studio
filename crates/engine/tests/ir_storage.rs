//! Public fixed IR backing witnesses; nested input resources and later copies are separate.
use perty_engine::{
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, IrStorageEntries, IrStorageQuote, IrStorageShape,
        ModulationDepth, ModulationUnit, NodeId, ParameterId, PlanDeclarations, PortId,
        SignalDomain,
    },
    quantities::SampleRate,
    script::{ProjectSeed, ScriptIdentity, ScriptStateId},
};
fn shape(n: usize, m: usize) -> IrStorageShape {
    let e = IrStorageEntries::new;
    IrStorageShape {
        nodes: e(n),
        edges: e(n),
        modulations: e(m),
        ..IrStorageShape::default()
    }
}
#[test]
fn public_fixed_builder_and_full_validation_peak_and_retention_fit_readonly_quote() {
    for n in [0, 1, 2, 3, 16, 65, 257] {
        for modulations in [0, 1, 4] {
            if n == 0 && modulations > 0 {
                continue;
            }
            let shape = shape(n, modulations);
            let mut quote = None;
            let info = allocation_counter::measure(|| {
                quote = Some(IrStorageQuote::for_shape(shape).unwrap())
            });
            assert_eq!(info.count_total, 0);
            let quote = quote.unwrap();
            let mut ir = None;
            let info = allocation_counter::measure(|| {
                let mut builder = GraphIr::builder_with_storage(shape).unwrap();
                for i in 0..n {
                    builder = builder.node(
                        NodeId::new(u32::try_from(i).unwrap()),
                        IrNodeKind::Silence,
                        ExecutionScope::Global,
                    );
                }
                for i in 0..n {
                    builder = builder.connect(
                        (NodeId::new(u32::try_from(i).unwrap()), PortId::FIRST),
                        (
                            NodeId::new(u32::try_from((i + 1) % n).unwrap()),
                            PortId::FIRST,
                        ),
                        SignalDomain::Audio,
                    );
                }
                for i in 0..modulations {
                    builder = builder.modulate(
                        (NodeId::new(u32::try_from(i % n).unwrap()), PortId::FIRST),
                        (NodeId::FIRST, ParameterId::FIRST),
                        ModulationDepth::new(ModulationUnit::Semitones, 1.0).unwrap(),
                    );
                }
                ir = Some(builder.build().unwrap());
            });
            let ir = ir.unwrap();
            assert!(info.bytes_max <= quote.construction_backing_bound().get());
            assert_eq!(
                u64::try_from(info.bytes_current).unwrap(),
                ir.storage_backing_bytes().unwrap().get()
            );
            assert!(
                ir.storage_backing_bytes().unwrap().get() <= quote.retained_backing_bound().get()
            );
            assert!(
                ir.build_backing_bytes().unwrap().get()
                    <= quote.build_quote().retained_backing_bound().get()
            );
        }
    }
    // Reserve all outer layouts even when optional inherited payloads are absent.
    let e = IrStorageEntries::new;
    let q = IrStorageShape {
        nodes: e(1),
        edges: e(1),
        tunings: e(1),
        samples: e(1),
        maps: e(1),
        modulations: e(1),
        scripts: e(1),
        declared_programs: e(1),
    };
    let quote = IrStorageQuote::for_shape(q).unwrap();
    let mut ir = None;
    let info = allocation_counter::measure(|| {
        ir = Some(GraphIr::builder_with_storage(q).unwrap().build().unwrap())
    });
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(
        u64::try_from(info.bytes_current).unwrap(),
        ir.unwrap().storage_backing_bytes().unwrap().get()
    );
    let mut overflow = shape(usize::MAX, 0);
    let info =
        allocation_counter::measure(|| assert!(IrStorageQuote::for_shape(overflow).is_err()));
    assert_eq!(info.count_total, 0);
    overflow.nodes = e(0);
    overflow.edges = e(usize::MAX);
    overflow.modulations = e(1);
    assert!(IrStorageQuote::for_shape(overflow).is_err());
}
fn program() -> perty_engine::script::ScriptProgram {
    let mut identity =
        ScriptIdentity::new(NodeId::new(10), ScriptStateId::new(1), ProjectSeed::new(7));
    identity
        .compile_control("out = 1", SampleRate::new(48_000.0).unwrap(), &[])
        .unwrap()
}
#[test]
fn normalized_work_rows_are_charged_with_inherited_declaration_deallocation_separate() {
    let program = program();
    let mut rows = Vec::with_capacity(11);
    rows.push(program.work());
    rows.push(program.work());
    let inherited = rows.capacity() * size_of::<perty_engine::ir::IrProgram>();
    let e = IrStorageEntries::new;
    let shape = IrStorageShape {
        nodes: e(1),
        scripts: e(1),
        declared_programs: e(rows.len()),
        ..IrStorageShape::default()
    };
    let quote = IrStorageQuote::for_shape(shape).unwrap();
    let decl = PlanDeclarations {
        programs: rows,
        ..PlanDeclarations::default()
    };
    let mut ir = None;
    let info = allocation_counter::measure(|| {
        ir = Some(
            GraphIr::builder_with_storage(shape)
                .unwrap()
                .script(program, ExecutionScope::Global)
                .declaring(decl)
                .build()
                .unwrap(),
        )
    });
    let ir = ir.unwrap();
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(
        info.bytes_current + i64::try_from(inherited).unwrap(),
        i64::try_from(ir.storage_backing_bytes().unwrap().get()).unwrap()
    );
    assert!(ir.storage_backing_bytes().unwrap().get() <= quote.retained_backing_bound().get());
    assert_eq!(ir.declarations().programs.len(), 1);
}
