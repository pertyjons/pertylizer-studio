use super::*;
use crate::tests::owned_patch_cases::{
    capture, fixture, limits, modulation_storage_fixture, profile, requests,
};
#[test]
fn readonly_native_ir_shape_actual_array_backing_and_returned_records_fit_quote() {
    let (data, assets) = fixture();
    let plain = capture(data, assets);
    for snapshot in [plain, modulation_storage_fixture()] {
        let selected = requests(&snapshot);
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let mut quote = None;
            let info = allocation_counter::measure(|| {
                quote = Some(
                    NativeProgram::graph_array_storage_quote(
                        &snapshot,
                        &selected,
                        limits(),
                        policy,
                    )
                    .unwrap(),
                )
            });
            assert_eq!(info.count_total, 0);
            let quote = quote.unwrap();
            assert_eq!(quote.ir_quote().shape().scripts.get(), 0);
            assert_eq!(quote.producer_entries().get(), 1);
            let binding = binding(&snapshot, &selected, &limits()).unwrap();
            let tables =
                BindingTableQuote::for_binding(&snapshot, &binding, &limits(), policy).unwrap();
            let mut arrays = None;
            let info = allocation_counter::measure(|| {
                arrays = Some((
                    source_storage::reserve::<&perty_project::graph::GraphNode>(
                        quote.reference_entries(),
                        "refs",
                    )
                    .unwrap(),
                    source_storage::reserve::<IrNode>(quote.node_entries(), "nodes").unwrap(),
                    source_storage::reserve::<perty_engine::ir::IrEdge>(
                        quote.edge_entries(),
                        "edges",
                    )
                    .unwrap(),
                    source_storage::reserve::<LoweredModulation>(
                        quote.modulation_entries(),
                        "mods",
                    )
                    .unwrap(),
                    source_storage::reserve::<Disposition>(quote.disposition_entries(), "reports")
                        .unwrap(),
                    source_storage::reserve::<NoteProducerDeclaration>(
                        quote.producer_entries(),
                        "producers",
                    )
                    .unwrap(),
                    NativeBindings::<NodeId, CoreNode>::prepare(
                        tables.authored_entries(),
                        "authored",
                    )
                    .unwrap(),
                    NativeBindings::<DerivedNodeIdentity, CoreNode>::prepare(
                        tables.derived_entries(),
                        "derived",
                    )
                    .unwrap(),
                ))
            });
            assert_eq!(info.bytes_max, quote.own_array_backing_bound().as_u64());
            assert_eq!(
                u64::try_from(info.bytes_current).unwrap(),
                quote.own_array_backing_bound().as_u64()
            );
            drop(arrays);
            let graph = lower_graph(
                &snapshot,
                &binding,
                profile(),
                &limits(),
                policy,
                VoiceOwnership::Exclusive,
            )
            .unwrap();
            assert!(
                returned_backing(&graph).unwrap().as_u64()
                    <= quote.returned_backing_bound().as_u64()
            );
            assert!(
                quote.construction_backing_bound().as_u64()
                    >= quote.own_array_backing_bound().as_u64()
                        + quote.ir_quote().construction_backing_bound().get()
            );
            let new = sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Exclusive,
            )
            .unwrap();
            let old = sources::ir_original::compile_original_ir(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Exclusive,
            )
            .unwrap();
            source_storage::tests::compare(&new, &old);
        }
    }
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            checked_ir(Err(perty_engine::ir::IrError::Storage(
                perty_engine::ir::IrStorageError::Allocation("test")
            ))),
            Err(Fault::IrStorage(
                perty_engine::ir::IrStorageError::Allocation("test")
            ))
        ))
    });
    assert_eq!(info.count_total, 0);
}
#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn mixed_native_ir_storage_keeps_producer_ranges_audio_and_late_split_validation() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let split =
        MixedVoiceSplit::new(HeldNoteCount::measured(1), HeldNoteCount::measured(1)).unwrap();
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let quote = NativeProgram::mixed_graph_array_storage_quote(
            &snapshot,
            &selected,
            limits(),
            policy,
            split,
        )
        .unwrap();
        assert_eq!(quote.producer_entries().get(), 2);
        let new = sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Mixed(split),
        )
        .unwrap();
        let old = sources::ir_original::compile_original_ir(
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
            VoiceOwnership::Mixed(split),
        )
        .unwrap();
        source_storage::tests::compare(&new, &old);
    }
    let invalid =
        MixedVoiceSplit::new(HeldNoteCount::measured(2), HeldNoteCount::measured(1)).unwrap();
    let quote = NativeProgram::mixed_graph_array_storage_quote(
        &snapshot,
        &selected,
        limits(),
        MixPolicy::FloatHeadroom,
        invalid,
    )
    .unwrap();
    assert_eq!(quote.producer_entries().get(), 2);
    let new = sources::compile(
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
        VoiceOwnership::Mixed(invalid),
    )
    .unwrap_err();
    let old = sources::ir_original::compile_original_ir(
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
        VoiceOwnership::Mixed(invalid),
    )
    .unwrap_err();
    assert_eq!(new.to_string(), old.to_string());
}
