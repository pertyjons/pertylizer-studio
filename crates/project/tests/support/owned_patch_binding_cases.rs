//! Preconstruction layout and actual compiler retention must agree.
use super::*;
use owned_patch::NativeProgram;

#[test]
fn selected_binding_quote_is_allocation_free_and_matches_both_actual_output_policies() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let requests = requests(&snapshot);
    for (policy, stages) in [(MixPolicy::FloatHeadroom, 8), (MixPolicy::V1Saturation, 10)] {
        let mut quote = None;
        let measured = allocation_counter::measure(|| {
            quote = Some(
                NativeProgram::binding_table_quote(&snapshot, &requests, limits(), policy).unwrap(),
            );
        });
        assert_eq!(measured.count_total, 0);
        let quote = quote.unwrap();
        assert_eq!(
            quote.authored_entries().get(),
            snapshot.document().data().instruments[0]
                .patch
                .graph
                .nodes
                .len()
        );
        assert_eq!(quote.derived_entries().get(), stages);
        let program = compile(&snapshot, policy);
        assert_eq!(
            quote.heap_bytes().unwrap(),
            program.binding_heap_bytes().unwrap()
        );
        assert_eq!(program.derived().len(), stages);
        assert!(render(&program, 256).iter().any(|sample| *sample > 0.1));
    }
}

#[test]
fn inactive_authored_nodes_are_quoted_without_changing_rendered_bindings() {
    let (mut data, assets) = fixture();
    let original = compile(
        &capture(data.clone(), assets.clone()),
        MixPolicy::FloatHeadroom,
    );
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut inactive = data.instruments[0].patch.graph.nodes[0].clone();
    inactive.id = mint(&mut batch);
    data.instruments[0].patch.graph.nodes.push(inactive);
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let snapshot = capture(data, assets);
    let quote = NativeProgram::binding_table_quote(
        &snapshot,
        &requests(&snapshot),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let program = compile(&snapshot, MixPolicy::FloatHeadroom);
    assert_eq!(program.authored(), original.authored());
    assert_eq!(program.derived(), original.derived());
    assert_eq!(render(&program, 256), render(&original, 256));
    assert_eq!(quote.authored_entries().get(), program.authored().len() + 1);
    assert_eq!(
        quote.heap_bytes().unwrap(),
        program.binding_heap_bytes().unwrap()
    );
}

#[test]
fn invalid_binding_and_source_capacity_refuse_without_allocating() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let requests = requests(&snapshot);
    let mut small = limits();
    small.graph_nodes = NodeCount::measured(1);
    let mut no_passes = limits();
    no_passes.passes = SourcePassCount::new(0);
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            NativeProgram::binding_table_quote(
                &snapshot,
                &requests,
                no_passes,
                MixPolicy::FloatHeadroom
            ),
            Err(owned_patch::Fault::Passes { .. })
        ));
        assert!(
            NativeProgram::binding_table_quote(&snapshot, &[], limits(), MixPolicy::FloatHeadroom)
                .is_err()
        );
        assert!(
            NativeProgram::binding_table_quote(
                &snapshot,
                &requests,
                small,
                MixPolicy::FloatHeadroom
            )
            .is_err()
        );
    });
    assert_eq!(measured.count_total, 0);
}
