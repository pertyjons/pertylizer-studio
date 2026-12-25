#[test]
fn retained_view_counts_spare_capacity_in_grant_table() {
    let mut plan = crate::identity::grouped_mixed_groups_plan();
    let before = plan.retained_view_backing_bytes().unwrap();
    let additional = plan.voice_group_grants.capacity() + 7;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        plan.voice_group_grants
            .try_reserve_exact(additional)
            .unwrap()
    });
    let after = plan.retained_view_backing_bytes().unwrap();
    assert_eq!(
        i128::from(measured.bytes_current),
        i128::from(after.get()) - i128::from(before.get())
    );
    assert!(plan.voice_group_grants.capacity() > plan.voice_group_grants.len());
}
