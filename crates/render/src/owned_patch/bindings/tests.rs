use super::*;
#[test]
fn sorted_identity_mapping_and_replacement_never_grow_after_preparation() {
    let mut table = NativeBindings::prepare(BindingEntries::new(3), "test").unwrap();
    let bytes = table.heap_bytes().unwrap();
    let measured = allocation_counter::measure(|| {
        assert_eq!(table.insert(9_u64, 90_u32).unwrap(), None);
        assert_eq!(table.insert(1, 10).unwrap(), None);
        assert_eq!(table.insert(5, 50).unwrap(), None);
        assert_eq!(table.insert(5, 51).unwrap(), Some(50));
        assert!(matches!(
            table.insert(7, 70),
            Err(Fault::BindingCapacity { .. })
        ));
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(table.heap_bytes().unwrap(), bytes);
    assert_eq!(
        table.iter().map(|(k, v)| (*k, *v)).collect::<Vec<_>>(),
        [(1, 10), (5, 51), (9, 90)]
    );
}
#[test]
fn layout_matches_backing_and_rejects_overflow_and_overgrant() {
    let count = BindingEntries::new(4);
    let quote = NativeBindings::<u64, u32>::required_heap(count).unwrap();
    let table = NativeBindings::<u64, u32>::prepare(count, "test").unwrap();
    assert_eq!(table.heap_bytes().unwrap(), quote);
    assert!(matches!(
        NativeBindings::<u64, u32>::required_heap(BindingEntries::new(usize::MAX)),
        Err(Fault::BindingLayout)
    ));
    let over = Vec::<(u64, u32)>::with_capacity(5);
    assert!(matches!(
        NativeBindings::from_reserved(over, count, "test"),
        Err(Fault::BindingGranted { .. })
    ));
}
#[test]
fn zero_sized_storage_and_bounded_set_copy_preserve_set_semantics() {
    let mut zero = NativeBindings::<(), ()>::prepare(BindingEntries::new(1), "zero").unwrap();
    zero.insert((), ()).unwrap();
    assert_eq!(zero.heap_bytes().unwrap().as_u64(), 0);
    let mut set = NativeSet::prepare(BindingEntries::new(2), "set").unwrap();
    set.insert(9_u64).unwrap();
    set.insert(9).unwrap();
    set.insert(4).unwrap();
    let copy = set.try_copy().unwrap();
    assert_eq!(copy.len(), 2);
    assert!(copy.contains(&9));
    assert!(matches!(set.insert(5), Err(Fault::BindingCapacity { .. })));
}
