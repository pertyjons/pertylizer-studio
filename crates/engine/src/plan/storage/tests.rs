#[test]
fn grouped_plan_view_charges_full_grants_and_step_boxes_without_allocating() {
    for plan in [
        crate::identity::grouped_plan_for_tests(),
        crate::identity::grouped_mixed_groups_plan(),
    ] {
        let mut held = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            held = Some(std::sync::Arc::new(plan.clone()))
        });
        let held = held.unwrap();
        let mut bytes = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(
                || bytes = Some(held.retained_view_backing_bytes().unwrap())
            ),
            0
        );
        assert_eq!(
            i128::from(measured.bytes_current),
            i128::from(bytes.unwrap().get())
        );
    }
}
