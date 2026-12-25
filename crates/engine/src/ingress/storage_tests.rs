use super::*;
use crate::{
    compile::storage::{PreparationEntries, PreparationStage, PreparationStorageError, faults},
    quantities::{ChannelLayout, HeldNoteCount, PreparedBytes, SampleRate},
    stream::StreamControl,
    time::{FrameCount, PlanPosition, StreamAnchor},
};
fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}
fn open(plan: CompiledPlan) -> (StreamControl, crate::render::PreparedRenderer) {
    StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
}
fn snapshot(store: &PerformanceIngress) -> String {
    // Independent successful preparations must issue different store IDs.
    format!("{store:?}").replace(&format!("{:?}", store.id), "IngressStoreId(ISSUED)")
}
#[test]
fn quoted_ingress_matches_frozen_initial_state_and_physical_five_buffer_storage() {
    for (plan, producer, mixed) in [
        (
            crate::identity::grouped_live_plan(),
            ProducerId::new(0),
            false,
        ),
        (
            crate::identity::grouped_plan_for_tests(),
            ProducerId::new(1),
            true,
        ),
        (
            crate::identity::grouped_mixed_groups_plan(),
            ProducerId::new(1),
            true,
        ),
    ] {
        let profile = profile();
        let (_control, renderer) = open(plan.clone());
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(
                || quote = Some(IngressStorageQuote::for_plan(&profile, &plan, producer).unwrap())
            ),
            0
        );
        let quote = quote.unwrap();
        let mut result = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            result = Some(
                faults::after(PreparationStage::Ingress, 5, || {
                    PerformanceIngress::prepare_with_id(
                        &profile,
                        &plan,
                        producer,
                        &renderer,
                        mixed,
                        PerformanceIngress::simulated_source(),
                        || Some(IngressStoreId(77)),
                    )
                })
                .unwrap(),
            );
        });
        let store = result.unwrap();
        assert_eq!(store.id, IngressStoreId(77));
        assert_eq!(measured.count_total, 5);
        assert_eq!(measured.bytes_max, quote.construction_backing_bound().get());
        assert_eq!(
            u64::try_from(measured.bytes_current).unwrap(),
            quote.retained_backing_bound().get()
        );
        assert_eq!(
            store.retained_backing_bytes().unwrap(),
            quote.retained_backing_bound()
        );
        assert_eq!(
            store.storage_bytes().unwrap(),
            quote.retained_storage_bound()
        );
        assert_eq!(
            store.storage_bytes().unwrap().get(),
            quote.retained_backing_bound().get()
                + u64::try_from(size_of::<PerformanceIngress>()).unwrap()
        );
        let old = PerformanceIngress::prepare_for_original(
            &profile,
            &plan,
            producer,
            &renderer,
            mixed,
            PerformanceIngress::simulated_source(),
        )
        .unwrap();
        assert_eq!(snapshot(&store), snapshot(&old));
    }
}
#[test]
fn every_ingress_allocation_refusal_consumes_no_id_and_preserves_live_control_renderer() {
    let plan = crate::identity::grouped_live_plan();
    let profile = profile();
    let (control, renderer) = open(plan.clone());
    let before = format!("{control:?} {renderer:?}");
    let producer = ProducerId::new(0);
    let quote = IngressStorageQuote::for_plan(&profile, &plan, producer).unwrap();
    for after in 0..5 {
        let mut issued = 0;
        let mut result = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            result = Some(faults::after(PreparationStage::Ingress, after, || {
                PerformanceIngress::prepare_with_id(
                    &profile,
                    &plan,
                    producer,
                    &renderer,
                    false,
                    PerformanceIngress::simulated_source(),
                    || {
                        issued += 1;
                        Some(IngressStoreId(77))
                    },
                )
            }));
        });
        assert_eq!(issued, 0);
        assert!(matches!(
            result.unwrap(),
            Err(IngressPrepareError::Storage(
                PreparationStorageError::Allocation {
                    stage: PreparationStage::Ingress,
                    ..
                }
            ))
        ));
        assert_eq!(measured.bytes_current, 0);
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
        assert_eq!(format!("{control:?} {renderer:?}"), before);
        assert!(PerformanceIngress::prepare(&profile, &plan, producer, &renderer).is_ok());
    }
    let counter = std::sync::atomic::AtomicU64::new(9);
    let refused = faults::after(PreparationStage::Ingress, 4, || {
        PerformanceIngress::prepare_with_id(
            &profile,
            &plan,
            producer,
            &renderer,
            false,
            PerformanceIngress::simulated_source(),
            || issue_ingress_store_id_from(&counter),
        )
    });
    assert!(refused.is_err());
    assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 9);
    let accepted = PerformanceIngress::prepare_with_id(
        &profile,
        &plan,
        producer,
        &renderer,
        false,
        PerformanceIngress::simulated_source(),
        || issue_ingress_store_id_from(&counter),
    )
    .unwrap();
    assert_eq!(accepted.id(), IngressStoreId(9));
    assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 10);
}
#[test]
fn exhausted_issuer_runs_only_after_buffers_and_frees_them_all() {
    let plan = crate::identity::grouped_live_plan();
    let profile = profile();
    let (_control, renderer) = open(plan.clone());
    let counter = std::sync::atomic::AtomicU64::new(u64::MAX);
    let mut result = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        result = Some(PerformanceIngress::prepare_with_id(
            &profile,
            &plan,
            ProducerId::new(0),
            &renderer,
            false,
            PerformanceIngress::simulated_source(),
            || issue_ingress_store_id_from(&counter),
        ))
    });
    assert_eq!(
        result.unwrap().unwrap_err(),
        IngressPrepareError::IdentitySpaceExhausted
    );
    assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), u64::MAX);
    assert_eq!(measured.count_total, 5);
    assert_eq!(measured.bytes_current, 0);
}
#[test]
fn unchanged_semantic_checks_precede_storage_and_identity_and_match_original_first_errors() {
    let profile = profile();
    let live = crate::identity::grouped_live_plan();
    let mixed = crate::identity::grouped_plan_for_tests();
    let (_control, renderer) = open(live.clone());
    let (_other, mixed_renderer) = open(mixed.clone());
    for (plan, renderer, producer, allow_mixed) in [
        (&mixed, &renderer, ProducerId::new(u16::MAX), false),
        (&live, &renderer, ProducerId::new(u16::MAX), false),
        (&mixed, &mixed_renderer, ProducerId::new(0), true),
        (&mixed, &mixed_renderer, ProducerId::new(1), false),
    ] {
        let mut calls = 0;
        let mut result = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| result =
                Some(faults::after(PreparationStage::Ingress, 0, || {
                    PerformanceIngress::prepare_with_id(
                        &profile,
                        plan,
                        producer,
                        renderer,
                        allow_mixed,
                        PerformanceIngress::simulated_source(),
                        || {
                            calls += 1;
                            Some(IngressStoreId(77))
                        },
                    )
                }))),
            0
        );
        let old = PerformanceIngress::prepare_for_original(
            &profile,
            plan,
            producer,
            renderer,
            allow_mixed,
            PerformanceIngress::simulated_source(),
        )
        .unwrap_err();
        assert_eq!(result.unwrap().unwrap_err(), old);
        assert_eq!(calls, 0);
    }
}
#[test]
fn static_ingress_shapes_reject_layout_overflow_without_any_allocation_or_identity() {
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            let entry = PreparationEntries::new;
            for (d, s, h) in [(usize::MAX, 0, 0), (0, usize::MAX, 0), (0, 0, usize::MAX)] {
                assert_eq!(
                    storage::IngressStorageQuote::for_counts(entry(d), entry(s), entry(h)),
                    Err(PreparationStorageError::Layout {
                        stage: PreparationStage::Ingress
                    })
                );
            }
            let zero =
                IngressStorageQuote::for_ranges(EventCount::NONE, &[], EventCount::NONE).unwrap();
            assert_eq!(zero.retained_backing_bound(), PreparedBytes::NONE);
            assert_eq!(
                zero.retained_storage_bound().get(),
                u64::try_from(size_of::<PerformanceIngress>()).unwrap()
            );
            let ranges = [HeldNoteCount::measured(2), HeldNoteCount::measured(3)];
            let q = IngressStorageQuote::for_ranges(
                EventCount::measured(8),
                &ranges,
                EventCount::measured(3),
            )
            .unwrap();
            let expected = 8 * size_of::<Option<IngressEntry>>()
                + 5 * size_of::<Option<PendingStart>>()
                + 8 * size_of::<Option<TimedEvent>>()
                + 23 * size_of::<Option<NoteIdentity>>();
            assert_eq!(
                q.retained_backing_bound().get(),
                u64::try_from(expected).unwrap()
            );
        }),
        0
    );
}

#[test]
fn actual_capacity_fee_tracks_each_buffer_even_when_its_logical_length_is_unchanged() {
    let plan = crate::identity::grouped_live_plan();
    let profile = profile();
    let (_control, renderer) = open(plan.clone());
    for buffer in 0..5 {
        let mut store =
            PerformanceIngress::prepare(&profile, &plan, ProducerId::new(0), &renderer).unwrap();
        let before = store.retained_backing_bytes().unwrap();
        let logical_before = snapshot(&store);
        let measured = crate::tests::render_allocation::measure_allocations(|| match buffer {
            0 => store.entries.try_reserve_exact(1).unwrap(),
            1 => store.pending.try_reserve_exact(1).unwrap(),
            2 => store.delayed_expressions.try_reserve_exact(1).unwrap(),
            3 => store.stolen_with_hold.try_reserve_exact(1).unwrap(),
            4 => store.stolen_transferred.try_reserve_exact(1).unwrap(),
            _ => unreachable!(),
        });
        assert_eq!(snapshot(&store), logical_before);
        assert!(measured.bytes_current > 0);
        assert_eq!(
            store.retained_backing_bytes().unwrap().get() - before.get(),
            u64::try_from(measured.bytes_current).unwrap()
        );
    }
}
