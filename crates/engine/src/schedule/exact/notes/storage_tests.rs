use super::*;
use crate::schedule::storage_fixture as fixture;
use crate::{
    ir::StealingPolicy,
    quantities::SampleRate,
    tempo::{
        Bpm, TempoMap,
        projection::{
            IntervalProjectionInput, ProjectionInputCount, ProjectionInterval, ProjectionLimits,
            ProjectionWork, project_intervals,
        },
    },
    time::FrameCount,
};
use std::cell::{Cell, RefCell};
#[derive(Debug)]
struct Intent<'a> {
    key: u32,
    target: Option<ExactNoteTarget>,
    label: usize,
    trace: &'a RefCell<Vec<(usize, char)>>,
    drops: &'a Cell<usize>,
}
impl ProjectedNoteIntent for Intent<'_> {
    type LogicalKey = u32;
    fn logical_key(&self) -> &u32 {
        self.trace.borrow_mut().push((self.label, 'k'));
        &self.key
    }
    fn target(&self) -> Option<ExactNoteTarget> {
        self.trace.borrow_mut().push((self.label, 't'));
        self.target
    }
}
impl Drop for Intent<'_> {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}
fn target(plan: &CompiledPlan) -> ExactNoteTarget {
    let crate::schedule::CompiledPayload::NoteOn {
        slot,
        key,
        velocity,
    } = fixture::event(plan, 0, true, 60).payload()
    else {
        unreachable!()
    };
    ExactNoteTarget::new(slot, key, velocity)
}
fn projection<'a>(
    plan: &CompiledPlan,
    specs: &[(u32, u64, u64, u8)],
    trace: &'a RefCell<Vec<(usize, char)>>,
    drops: &'a Cell<usize>,
) -> PreparedIntervalProjection<Intent<'a>> {
    let inputs: Vec<_> = specs
        .iter()
        .enumerate()
        .map(|(label, (key, start, end, kind))| {
            let intent = Intent {
                key: *key,
                target: if *kind == 2 { None } else { Some(target(plan)) },
                label,
                trace,
                drops,
            };
            if *kind == 1 {
                IntervalProjectionInput::Omitted(intent)
            } else {
                IntervalProjectionInput::Interval {
                    interval: ProjectionInterval::new(
                        MusicalTick::new(*start),
                        MusicalTick::new(*end),
                    )
                    .unwrap(),
                    payload: intent,
                }
            }
        })
        .collect();
    let map = TempoMap::new(
        Bpm::new(120.0).unwrap(),
        &[],
        SampleRate::new(48000.0).unwrap(),
    )
    .unwrap();
    project_intervals(
        map,
        inputs,
        ProjectionLimits {
            inputs: ProjectionInputCount::new(10000),
            work: ProjectionWork::new(1000000),
        },
    )
    .unwrap()
}
fn limits() -> ExactNoteBuildLimits {
    ExactNoteBuildLimits {
        events: ExactNoteEventCount::new(100000),
        work: ProjectionWork::new(1000000),
    }
}
fn storage_error(error: &ExactNoteBuildError) -> bool {
    match error {
        ExactNoteBuildError::Storage(ScheduleStorageError::Allocation(_)) => true,
        ExactNoteBuildError::Admission(failure) => matches!(
            failure.cause(),
            ExactCompiledStreamError::Storage(ScheduleStorageError::Allocation(_))
                | ExactCompiledStreamError::Lifecycle(
                    crate::schedule::SchedulePrepareError::Storage(
                        ScheduleStorageError::Allocation(_)
                    )
                )
                | ExactCompiledStreamError::Partition(crate::identity::IdentityError::Storage(
                    crate::identity::IdentityStorageError::Allocation(_)
                ))
        ),
        _ => false,
    }
}
#[test]
fn every_projected_reservation_refusal_destroys_partial_owners_without_cloning_payloads() {
    for policy in [
        StealingPolicy::None,
        StealingPolicy::Oldest {
            fade: FrameCount::new(8),
        },
    ] {
        let plan = fixture::plan(policy, 1);
        let specs = [(1, 0, 10, 0)];
        for after in 0..if policy == StealingPolicy::None {
            14
        } else {
            17
        } {
            let trace = RefCell::new(Vec::with_capacity(2));
            let drops = Cell::new(0);
            let input = projection(&plan, &specs, &trace, &drops);
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    let error = arrays::faults::after(after, || {
                        admit_projected_notes(&plan, input, limits())
                    })
                    .unwrap_err();
                    assert!(storage_error(&error));
                }),
                u64::try_from(2 * after + if after >= 8 { 6 } else { 2 }).unwrap()
            );
            assert_eq!(drops.get(), 1);
        }
        for after in 0..2 {
            let trace = RefCell::new(Vec::with_capacity(2));
            let drops = Cell::new(0);
            let input = projection(&plan, &specs, &trace, &drops);
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    let error = crate::identity::fail_storage_after(after, || {
                        admit_projected_notes(&plan, input, limits())
                    })
                    .unwrap_err();
                    assert!(storage_error(&error));
                }),
                u64::try_from(18 + 2 * after).unwrap()
            );
            assert_eq!(drops.get(), 1);
        }
        let before = ExactNoteIssuer::new().unwrap().id();
        let trace = RefCell::new(Vec::with_capacity(2));
        let drops = Cell::new(0);
        assert!(
            arrays::faults::after(4, || admit_projected_notes(
                &plan,
                projection(&plan, &specs, &trace, &drops),
                limits()
            ))
            .is_err()
        );
        let after = ExactNoteIssuer::new().unwrap().id();
        assert!(after.as_u64() > before.as_u64() + 1);
    }
}
#[test]
fn quotes_do_not_invoke_intents_and_retained_capacities_match_without_payload_copies() {
    let plan = fixture::plan(StealingPolicy::None, 1);
    let specs = [(9, 0, 10, 0), (8, 20, 30, 1)];
    let trace = RefCell::new(Vec::with_capacity(4));
    let drops = Cell::new(0);
    let input = projection(&plan, &specs, &trace, &drops);
    let mut quote = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            quote = Some(ProjectedNoteStorageQuote::for_projection(&plan, &input).unwrap());
        }),
        0
    );
    assert!(trace.borrow().is_empty());
    let quote = quote.unwrap();
    let admitted = admit_projected_notes(&plan, input, limits()).unwrap();
    assert_eq!(
        admitted.additional_backing_bytes().unwrap(),
        quote.retained_additional_backing_bound()
    );
    assert_eq!(*trace.borrow(), [(0, 'k'), (0, 't'), (1, 'k'), (1, 't')]);
    assert_eq!(drops.get(), 0);
    drop(admitted);
    assert_eq!(drops.get(), 2);
    assert_eq!(
        ProjectedNoteStorageQuote::for_capacity::<Intent<'_>>(
            &plan,
            ProjectionInputCount::new(usize::MAX)
        ),
        Err(ScheduleStorageError::Layout)
    );
}
