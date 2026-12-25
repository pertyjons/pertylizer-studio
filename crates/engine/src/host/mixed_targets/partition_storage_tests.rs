use super::*;
use crate::{identity::ProducerId, quantities::PreparedBytes};
fn compare(plan: &CompiledPlan, first: u32, second: u32, expected_success: bool) {
    let a = Range::checked(0, first).unwrap();
    let b = Range::checked(first, second).unwrap();
    let new = build_partition(plan, ProducerId::new(0), ProducerId::new(1), a, b);
    let old = partition_original::build_partition_original(
        plan,
        ProducerId::new(0),
        ProducerId::new(1),
        a,
        b,
    );
    assert_eq!(new.is_ok(), expected_success, "split {first}/{second}");
    assert_eq!(
        old.is_ok(),
        expected_success,
        "original split {first}/{second}"
    );
    match (new, old) {
        (Ok(new), Ok(old)) => assert_eq!(format!("{new:?}"), format!("{old:?}")),
        (Err(new), Err(old)) => assert_eq!(new, old),
        _ => panic!("partition admission changed"),
    }
}
#[test]
fn bounded_partition_matches_frozen_roles_rows_restoration_and_first_errors() {
    for (plan, outcomes) in [
        (
            crate::identity::grouped_plan_for_tests(),
            [false, true, false, false, false, false],
        ),
        (
            crate::identity::grouped_mixed_groups_plan(),
            [false, false, true, true, true, false],
        ),
    ] {
        for ((a, b), expected) in [(1, 1), (2, 1), (2, 2), (1, 3), (3, 1), (1, 6)]
            .into_iter()
            .zip(outcomes)
        {
            compare(&plan, a, b, expected);
        }
    }
}
#[test]
fn partition_quote_is_pure_and_covers_actual_construction_and_full_view_getter() {
    let plan = crate::identity::grouped_mixed_groups_plan();
    let mut quote = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            quote = Some(MixedPartitionStorageQuote::for_plan(&plan).unwrap());
        }),
        0
    );
    let quote = quote.unwrap();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert!(
                MixedPartitionStorageQuote::for_shape(
                    crate::compile::storage::PreparationEntries::new(usize::MAX),
                    crate::compile::storage::PreparationEntries::new(0),
                    crate::compile::storage::PreparationEntries::new(0)
                )
                .is_err()
            );
        }),
        0
    );
    let mut held = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        held = Some(Arc::new(
            build_partition(
                &plan,
                ProducerId::new(0),
                ProducerId::new(1),
                Range::checked(0, 2).unwrap(),
                Range::checked(2, 2).unwrap(),
            )
            .unwrap(),
        ));
    });
    assert!(measured.bytes_max <= quote.construction_backing_bound().get());
    let held = held.unwrap();
    assert!(!held.shared_sum_nodes().is_empty());
    assert!(!held.global_nodes().is_empty());
    assert!(!held.compiled_rows().is_empty() && !held.live_rows().is_empty());
    assert_eq!(
        u64::try_from(measured.bytes_current).unwrap(),
        held.retained_view_backing_bytes().unwrap().get()
    );
    assert_eq!(
        held.retained_view_backing_bytes().unwrap(),
        quote.retained_view_backing_bound()
    );
    // The getter reports a whole view regardless of sharing. Owner charging is
    // separate and is not proved by cloning an Arc here.
    let alias = Arc::clone(&held);
    assert_eq!(
        alias.retained_view_backing_bytes().unwrap(),
        quote.retained_view_backing_bound()
    );
    assert!(quote.retained_view_backing_bound() > PreparedBytes::NONE);
}
#[test]
fn every_partition_array_allocation_failure_releases_new_backing() {
    let plan = crate::identity::grouped_mixed_groups_plan();
    let before = plan.clone();
    let mut held = None;
    let baseline = crate::tests::render_allocation::measure_allocations(|| {
        held = Some(
            build_partition(
                &plan,
                ProducerId::new(0),
                ProducerId::new(1),
                Range::checked(0, 2).unwrap(),
                Range::checked(2, 2).unwrap(),
            )
            .unwrap(),
        );
    });
    assert_eq!(baseline.count_total, 12);
    drop(held);
    for after in 0..usize::try_from(baseline.count_total).unwrap() {
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            let result = crate::compile::storage::faults::after(
                crate::compile::storage::PreparationStage::MixedTargetBinding,
                after,
                || {
                    build_partition(
                        &plan,
                        ProducerId::new(0),
                        ProducerId::new(1),
                        Range::checked(0, 2).unwrap(),
                        Range::checked(2, 2).unwrap(),
                    )
                },
            );
            assert!(matches!(
                result,
                Err(MixedTargetError::Storage(
                    crate::compile::storage::PreparationStorageError::Allocation { .. }
                ))
            ));
        });
        assert_eq!(measured.bytes_current, 0);
        assert_eq!(plan, before);
    }
}
