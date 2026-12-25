use super::*;
use crate::{
    compile::{
        lowering_schedule::tests as schedule, lowering_tables::tests as tables,
        modulation_work::tests as modulation, post_lowering_tests, routing::tests as routing,
        sampler_preparation_tests,
    },
    ir::{ExecutionScope, IrStorageEntries},
    quantities::VoiceCount,
    tests::render_allocation::measure_allocations,
};
fn shape(ir: &GraphIr) -> NativeCompilationStorageShape {
    let e = IrStorageEntries::new;
    NativeCompilationStorageShape::new(
        IrStorageShape {
            nodes: e(ir.nodes().len()),
            edges: e(ir.edges().len()),
            modulations: e(ir.modulations().len()),
            tunings: e(ir.tunings().len()),
            samples: e(ir.samples().len()),
            maps: e(ir.maps().len()),
            scripts: e(ir.scripts().len()),
            declared_programs: e(ir.declarations().programs.len()),
        },
        ir.voice_instances(),
        PreparationEntries::new(ir.declarations().note_producers.len()),
        PreparationEntries::new(ir.declarations().authored_sources.len()),
        NativeSamplerStorageShape::new(
            PreparationEntries::new(
                ir.nodes()
                    .iter()
                    .filter(|n| {
                        matches!(
                            n.kind(),
                            IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
                        )
                    })
                    .count(),
            ),
            SamplerZoneCount::measured(
                u32::try_from(ir.maps().iter().map(|m| m.zones().len()).max().unwrap_or(0))
                    .unwrap(),
            ),
        ),
    )
}
fn fixtures() -> Vec<GraphIr> {
    vec![
        GraphIr::empty(),
        GraphIr::builder()
            .node(NodeId::new(1), IrNodeKind::Output, ExecutionScope::Global)
            .build()
            .unwrap(),
        tables::global_monitor(),
        tables::graph(0, false, false, false),
        tables::graph(1, false, false, false),
        tables::graph(3, true, false, true),
        schedule::feedback(),
        routing::rich(true, false),
        modulation::graph(3, true, false, true),
        post_lowering_tests::fixture(0, false, false, true),
        sampler_preparation_tests::fixture_with_policy(false).0,
        sampler_preparation_tests::fixture_with_policy(true).0,
    ]
}
#[test]
fn static_pricing_and_guard_allocate_nothing_and_dominate_real_ir_quotes_including_zero_identities()
{
    let mut zero = false;
    let mut single = false;
    for ir in fixtures() {
        zero |= ir.identity_indices() == 0;
        single |= ir.voice_instances().get() == 1;
        let bounds = shape(&ir);
        let mut price = None;
        assert_eq!(
            measure_allocations(
                || price = Some(NativeCompilationStorageQuote::for_shape(bounds).unwrap())
            )
            .count_total,
            0
        );
        let price = price.unwrap();
        assert_eq!(price.shape(), bounds);
        assert_eq!(
            measure_allocations(|| price.check_graph(&ir).unwrap()).count_total,
            0
        );
        let exact = CompilationStorageQuote::for_graph(&ir).unwrap();
        assert!(
            price.construction_backing_bound().get() >= exact.construction_backing_bound().get(),
            "{price:?} {exact:?}"
        );
        assert!(
            price.retained_backing_bound().get() >= exact.retained_backing_bound().get(),
            "{price:?} {exact:?}"
        );
    }
    assert!(zero && single);
}
#[test]
fn borrowed_ir_quote_refactor_matches_complete_parent_quote_with_scripts_and_producers() {
    let mut all = fixtures();
    all.extend([
        post_lowering_tests::fixture(2, false, false, true),
        post_lowering_tests::fixture(0, true, true, true),
    ]);
    for ir in all {
        let a = CompilationStorageQuote::for_graph(&ir).unwrap();
        let b = CompilationStorageQuote::for_graph_original(&ir).unwrap();
        assert_eq!(a, b);
    }
}
#[test]
fn each_underestimated_shape_field_is_refused_without_allocating() {
    let mut found = std::collections::BTreeSet::new();
    for ir in fixtures() {
        let full = shape(&ir);
        for field in 0..11 {
            let mut s = full;
            let changed = match field {
                0 if s.ir.nodes.get() > 0 => {
                    s.ir.nodes = IrStorageEntries::new(0);
                    true
                }
                1 if s.ir.edges.get() > 0 => {
                    s.ir.edges = IrStorageEntries::new(0);
                    true
                }
                2 if s.ir.modulations.get() > 0 => {
                    s.ir.modulations = IrStorageEntries::new(0);
                    true
                }
                3 if s.ir.tunings.get() > 0 => {
                    s.ir.tunings = IrStorageEntries::new(0);
                    true
                }
                4 if s.ir.samples.get() > 0 => {
                    s.ir.samples = IrStorageEntries::new(0);
                    true
                }
                5 if s.ir.maps.get() > 0 => {
                    s.ir.maps = IrStorageEntries::new(0);
                    true
                }
                6 if s.voices.get() > 1 => {
                    s.voices = VoiceCount::measured(1);
                    true
                }
                7 if s.producers.get() > 0 => {
                    s.producers = PreparationEntries::new(0);
                    true
                }
                8 if s.authored_sources.get() > 0 => {
                    s.authored_sources = PreparationEntries::new(0);
                    true
                }
                9 if s.samplers.nodes.get() > 0 => {
                    s.samplers.nodes = PreparationEntries::new(0);
                    true
                }
                10 if s.samplers.zones.get() > 0 => {
                    s.samplers.zones = SamplerZoneCount::measured(0);
                    true
                }
                _ => false,
            };
            if !changed {
                continue;
            }
            let q = NativeCompilationStorageQuote::for_shape(s).unwrap();
            assert_eq!(
                measure_allocations(|| assert!(matches!(
                    q.check_graph(&ir),
                    Err(CompilationStorageError::Preparation(
                        PreparationStorageError::Capacity { .. }
                    ))
                )))
                .count_total,
                0
            );
            found.insert(field);
        }
    }
    assert_eq!(found.len(), 11);
}
#[test]
fn generated_state_is_explicitly_outside_static_scope_and_extreme_shapes_do_not_allocate() {
    let scripted = post_lowering_tests::fixture(1, false, false, true);
    assert!(matches!(
        NativeCompilationStorageQuote::for_shape(shape(&scripted)),
        Err(CompilationStorageError::UnsupportedNative(_))
    ));
    let mut hidden = shape(&scripted);
    hidden.ir.scripts = IrStorageEntries::new(0);
    hidden.ir.declared_programs = IrStorageEntries::new(0);
    assert!(matches!(
        NativeCompilationStorageQuote::for_shape(hidden)
            .unwrap()
            .check_graph(&scripted),
        Err(CompilationStorageError::UnsupportedNative(_))
    ));
    let runtime = post_lowering_tests::fixture(0, true, true, true);
    assert!(matches!(
        NativeCompilationStorageQuote::for_shape(shape(&runtime))
            .unwrap()
            .check_graph(&runtime),
        Err(CompilationStorageError::UnsupportedNative(_))
    ));
    let empty = shape(&GraphIr::empty());
    for field in 0..9 {
        let mut huge = empty;
        match field {
            0 => huge.ir.nodes = IrStorageEntries::new(usize::MAX),
            1 => huge.ir.edges = IrStorageEntries::new(usize::MAX),
            2 => huge.ir.modulations = IrStorageEntries::new(usize::MAX),
            3 => huge.ir.samples = IrStorageEntries::new(usize::MAX),
            4 => huge.ir.tunings = IrStorageEntries::new(usize::MAX),
            5 => huge.producers = PreparationEntries::new(usize::MAX),
            6 => huge.authored_sources = PreparationEntries::new(usize::MAX),
            7 => huge.samplers.nodes = PreparationEntries::new(usize::MAX),
            _ => {
                huge.samplers.nodes = PreparationEntries::new(1);
                huge.samplers.zones = SamplerZoneCount::measured(u32::MAX);
            }
        }
        assert_eq!(
            measure_allocations(|| assert!(
                NativeCompilationStorageQuote::for_shape(huge).is_err()
            ))
            .count_total,
            0
        );
    }
    let mut zero = empty;
    zero.voices = VoiceCount::measured(0);
    assert!(NativeCompilationStorageQuote::for_shape(zero).is_err());
}
