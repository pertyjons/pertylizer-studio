use super::*;
fn compare(new: NodeDescriptor<'_>, old: &metadata_original::OriginalDescriptor) {
    assert!(new.kernel.is_same(old.kernel));
    assert_eq!(new.in_place_safe, old.in_place_safe);
    assert_eq!(new.note_control, old.note_control);
    assert_eq!(new.ports.iter().collect::<Vec<_>>(), old.ports);
    assert_eq!(new.controls.iter().collect::<Vec<_>>(), old.controls);
}
#[test]
fn every_native_descriptor_and_inserted_operation_preserves_parent_values_without_backing() {
    for kind in tests::every_kind() {
        let old = metadata_original::descriptor_original(kind);
        let new = descriptor(kind);
        match (new, old) {
            (Some(new), Some(old)) => {
                compare(new.clone(), &old);
                assert_eq!(
                    crate::tests::render_allocation::count_allocs(|| {
                        let copy = new.clone();
                        assert_eq!(copy.ports.iter().count(), old.ports.len());
                        assert_eq!(copy.controls.iter().count(), old.controls.len());
                        assert!(descriptor(kind).is_some());
                    }),
                    0
                );
            }
            (None, None) => {}
            _ => panic!("descriptor availability changed"),
        }
        for stream in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            let old = metadata_original::ports_original(kind, stream);
            assert_eq!(ports(kind, stream), old);
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    let values = port_specs(kind, stream);
                    assert!(values.into_iter().eq(old.iter().copied()));
                }),
                0
            );
        }
    }
    for (new, old) in [
        (
            copy_descriptor(),
            metadata_original::copy_descriptor_original(),
        ),
        (
            accumulate_descriptor(),
            metadata_original::accumulate_descriptor_original(),
        ),
        (
            latency_descriptor(),
            metadata_original::latency_descriptor_original(),
        ),
    ] {
        compare(new, &old);
    }
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            let _copy = copy_descriptor();
            let _sum = accumulate_descriptor();
            let _line = latency_descriptor();
        }),
        0
    );
}
