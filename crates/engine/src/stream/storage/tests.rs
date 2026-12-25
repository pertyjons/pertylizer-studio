use super::*;
use crate::schedule::storage_fixture as fixture;
mod parent;
use crate::{
    ir::StealingPolicy,
    schedule::{CompiledEventScheduler, PlanEvent},
    time::{FrameCount, SampleTime},
};

// Test-only branch of one cold input, retaining the same table/epoch so full
// candidate contents can be compared without normalizing identity or time.
// It never enters a qualified host or authorizes native recording evidence.
fn fork(source: &StreamControl) -> StreamControl {
    StreamControl {
        epoch: source.epoch,
        plan: Arc::clone(&source.plan),
        anchor: source.anchor,
        minter: source.minter.working_copy().unwrap(),
        outstanding: source.outstanding.clone(),
        in_force: source.in_force,
        last_issued: source.last_issued,
        has_scheduler: source.has_scheduler,
        live_candidates: source.live_candidates,
        live_notes_open: source.live_notes_open,
        ingress_store: source.ingress_store,
    }
}
fn source(
    policy: StealingPolicy,
    voices: u32,
    pairs: usize,
) -> (StreamControl, AdmittedCompiledStream) {
    let plan = fixture::plan(policy, voices);
    let mut events = Vec::new();
    for index in 0..pairs {
        let at = u64::try_from(index).unwrap() * 100;
        for (at, on) in [(at, true), (at + 30, false)] {
            events.push(PlanEvent::new(
                PlanPosition::new(at),
                fixture::event(&plan, at, on, 60).payload(),
            ));
        }
    }
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let (mut control, _) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let _scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
    (control, stream)
}

#[test]
fn activation_storage_matches_complete_parent_for_history_loops_and_policies() {
    for policy in [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        StealingPolicy::SameNote {
            fade: FrameCount::ZERO,
        },
    ] {
        for voices in [1, 4] {
            for pairs in [0, 1, 8] {
                let (source, stream) = source(policy, voices, pairs);
                for position in [0, 15, 30, 75, 150] {
                    for looped in [false, true] {
                        let request = ActivationRequest {
                            at: SampleTime::ZERO,
                            position: PlanPosition::new(position),
                            loop_interval: looped.then(|| {
                                LoopInterval::new(PlanPosition::ZERO, PlanPosition::new(128))
                                    .unwrap()
                            }),
                        };
                        let mut current = fork(&source);
                        let mut original = fork(&source);
                        let quote = TransportActivationStorageQuote::for_plan(
                            current.plan(),
                            ScheduleEventCount::new(stream.events().len()),
                        )
                        .unwrap();
                        assert_eq!(
                            crate::tests::render_allocation::count_allocs(|| {
                                let _quote = TransportActivationStorageQuote::for_plan(
                                    current.plan(),
                                    ScheduleEventCount::new(stream.events().len()),
                                )
                                .unwrap();
                            }),
                            0
                        );
                        let mut result = None;
                        let info = crate::tests::render_allocation::measure_allocations(|| {
                            result = Some(current.plan_activation(&stream, request));
                        });
                        assert!(info.bytes_max <= quote.construction_backing_bound().get());
                        assert!(
                            u64::try_from(info.bytes_current).unwrap()
                                <= quote.retained_backing_bound().get()
                        );
                        let actual = result.unwrap();
                        let expected = original.plan_addressed_activation_parent(
                            stream.plan(),
                            stream.events(),
                            request,
                            crossing::CrossingMode::Expand,
                        );
                        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
                        assert_eq!(current.last_issued, original.last_issued);
                        assert_eq!(current.live_candidates, original.live_candidates);
                        assert_eq!(
                            format!("{:?}", current.minter),
                            format!("{:?}", original.minter)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn activation_storage_refusals_preserve_source_and_drop_every_partial_buffer() {
    let (source, stream) = source(
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        4,
        8,
    );
    let request = ActivationRequest {
        at: SampleTime::ZERO,
        position: PlanPosition::new(15),
        loop_interval: None,
    };
    let mut successful = fork(&source);
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        let _candidate = successful.plan_activation(&stream, request).unwrap();
    });
    let mut refusals = 0;
    let mut succeeded = false;
    for rank in 0..=usize::try_from(allocations).unwrap() {
        let mut current = fork(&source);
        let before = format!("{current:?}");
        let mut result = None;
        let info = crate::tests::render_allocation::measure_allocations(|| {
            result = Some(arrays::faults::after(rank, || {
                current.plan_activation(&stream, request)
            }));
        });
        match result.unwrap() {
            Ok(_) => {
                succeeded = true;
                break;
            }
            Err(error) => {
                assert!(matches!(
                    error,
                    ActivationBuildError::Storage(ScheduleStorageError::Allocation(_))
                        | ActivationBuildError::Stamp(
                            crate::schedule::SchedulePrepareError::Storage(
                                ScheduleStorageError::Allocation(_)
                            )
                        )
                ));
                assert_eq!(format!("{current:?}"), before);
                assert_eq!(info.bytes_current, 0);
                assert_eq!(info.count_current, 0);
                refusals += 1;
            }
        }
    }
    assert!(succeeded);
    assert!(refusals > 0);
    let info = crate::tests::render_allocation::measure_allocations(|| {
        assert!(matches!(
            TransportActivationStorageQuote::for_plan(
                source.plan(),
                ScheduleEventCount::new(usize::MAX)
            ),
            Err(ScheduleStorageError::Layout)
        ));
    });
    assert_eq!(info.count_total, 0);
}

#[test]
fn ordinary_events_do_not_reserve_crossing_expansion_and_logical_mode_uses_its_own_quote() {
    let (source, stream) = source(StealingPolicy::None, 16, 8);
    let request = ActivationRequest {
        at: SampleTime::ZERO,
        position: PlanPosition::ZERO,
        loop_interval: None,
    };
    let mut current = fork(&source);
    let candidate = current.plan_activation(&stream, request).unwrap();
    assert!(!candidate.events.is_empty());
    assert_eq!(candidate.events.capacity(), candidate.events.len());
    assert!(
        crossing::expanded_capacity(source.plan(), candidate.events.len()).unwrap()
            > candidate.events.capacity()
    );

    let input = ScheduleEventCount::new(stream.events().len());
    let logical = TransportActivationStorageQuote::for_mode(
        source.plan(),
        input,
        crossing::CrossingMode::Logical,
    )
    .unwrap();
    let expanded = TransportActivationStorageQuote::for_plan(source.plan(), input).unwrap();
    assert_eq!(
        logical.expanded_events(),
        ScheduleStorageQuote::for_plan(source.plan(), input)
            .unwrap()
            .stamped_event_capacity()
    );
    assert!(logical.construction_backing_bound() < expanded.construction_backing_bound());
    for position in [0, 15, 30, 75, 150] {
        let request = ActivationRequest {
            position: PlanPosition::new(position),
            ..request
        };
        let mut current = fork(&source);
        let mut original = fork(&source);
        let mut result = None;
        let info = crate::tests::render_allocation::measure_allocations(|| {
            result = Some(current.plan_activation_crossing(
                &stream,
                request,
                crossing::CrossingMode::Logical,
            ));
        });
        assert!(info.bytes_max <= logical.construction_backing_bound().get());
        let expected = original.plan_addressed_activation_parent(
            stream.plan(),
            stream.events(),
            request,
            crossing::CrossingMode::Logical,
        );
        assert_eq!(format!("{:?}", result.unwrap()), format!("{expected:?}"));
    }
}
