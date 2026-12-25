//! Actual public stamping bytes; inherited plan/input/minter allocations are outside measurement.
use perty_engine as engine;
#[path = "support/schedule_storage_fixture.rs"]
mod fixture;
use engine::{
    identity::{IdentityTable, NoteIdentity},
    ir::StealingPolicy,
    render::TimedEvent,
    schedule::{ScheduleEventCount, ScheduleStorageError, ScheduleStorageQuote, stamp_into},
    time::{FrameCount, StreamEpoch},
};
#[test]
fn public_stamping_peak_and_retained_arrays_fit_allocation_free_quotes() {
    for policy in [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::ZERO,
        },
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        StealingPolicy::SameNote {
            fade: FrameCount::new(8),
        },
    ] {
        let plan = fixture::plan(policy, 1);
        for pairs in [0, 1, 8, 64, 256] {
            for held in [false, true] {
                let mut events = Vec::new();
                for index in 0..pairs {
                    let time = u64::try_from(index * 100).unwrap();
                    events.push(fixture::event(&plan, time, true, 60));
                    events.push(fixture::event(&plan, time + 30, false, 60));
                }
                if held {
                    events.push(fixture::event(
                        &plan,
                        u64::try_from(pairs * 100).unwrap(),
                        true,
                        60,
                    ));
                }
                let mut quote = None;
                let info = allocation_counter::measure(|| {
                    quote = Some(
                        ScheduleStorageQuote::for_plan(
                            &plan,
                            ScheduleEventCount::new(events.len()),
                        )
                        .unwrap(),
                    );
                });
                assert_eq!(info.count_total, 0);
                let quote = quote.unwrap();
                let mut minter =
                    IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap();
                let mut result = None;
                let info = allocation_counter::measure(|| {
                    result = Some(
                        stamp_into(&mut minter, &plan, StreamEpoch::from_raw(0), &events).unwrap(),
                    );
                });
                let (events, outstanding) = result.unwrap();
                assert!(info.bytes_max <= quote.construction_backing_bound().get());
                assert_eq!(
                    u64::try_from(info.bytes_current).unwrap(),
                    quote.retained_backing_bound().get()
                );
                let actual = events.capacity() * size_of::<TimedEvent>()
                    + outstanding.capacity() * size_of::<NoteIdentity>();
                assert_eq!(
                    u64::try_from(actual).unwrap(),
                    quote.retained_backing_bound().get()
                );
                assert_eq!(outstanding.len(), usize::from(held));
            }
        }
        if policy != StealingPolicy::None {
            let events = [
                fixture::event(&plan, 0, true, 60),
                fixture::event(&plan, 4, true, 61),
                fixture::event(&plan, 20, false, 60),
                fixture::event(&plan, 30, false, 61),
            ];
            let quote =
                ScheduleStorageQuote::for_plan(&plan, ScheduleEventCount::new(events.len()))
                    .unwrap();
            let mut minter =
                IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap();
            let mut result = None;
            let info = allocation_counter::measure(|| {
                result = Some(
                    stamp_into(&mut minter, &plan, StreamEpoch::from_raw(0), &events).unwrap(),
                );
            });
            let (events, outstanding) = result.unwrap();
            assert!(info.bytes_max <= quote.construction_backing_bound().get());
            assert_eq!(
                u64::try_from(info.bytes_current).unwrap(),
                quote.retained_backing_bound().get()
            );
            assert!(outstanding.is_empty());
            assert!(!events.is_empty());
        }
    }
}
#[test]
fn overflow_quotes_and_semantic_refusals_release_all_new_stamping_storage() {
    let plan = fixture::plan(
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
        1,
    );
    let info = allocation_counter::measure(|| {
        assert_eq!(
            ScheduleStorageQuote::for_plan(&plan, ScheduleEventCount::new(usize::MAX)),
            Err(ScheduleStorageError::Layout)
        );
    });
    assert_eq!(info.count_total, 0);
    let events = [fixture::event(&plan, 0, false, 60)];
    let mut minter = IdentityTable::from_admitted_ranges(plan.note_producer_ranges()).unwrap();
    let before = format!("{minter:?}");
    let quote = ScheduleStorageQuote::for_plan(&plan, ScheduleEventCount::new(1)).unwrap();
    let info = allocation_counter::measure(|| {
        assert!(stamp_into(&mut minter, &plan, StreamEpoch::from_raw(0), &events).is_err());
    });
    assert!(info.bytes_max <= quote.construction_backing_bound().get());
    assert_eq!(info.bytes_current, 0);
    assert_eq!(format!("{minter:?}"), before);
}
