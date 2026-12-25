use super::*;
use crate::{quantities::SampleRate, tempo::Bpm};
fn map(bpm: f64) -> TempoMap {
    TempoMap::new(
        Bpm::new(bpm).unwrap(),
        &[],
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap()
}
fn limits() -> ProjectionLimits {
    ProjectionLimits {
        inputs: ProjectionInputCount::new(10_000),
        work: ProjectionWork::new(100_000),
    }
}
fn inputs(values: &[(u64, u64, u32)]) -> Vec<IntervalProjectionInput<u32>> {
    values
        .iter()
        .map(|&(start, end, payload)| {
            if start == end {
                IntervalProjectionInput::Omitted(payload)
            } else {
                IntervalProjectionInput::Interval {
                    interval: ProjectionInterval::new(
                        MusicalTick::new(start),
                        MusicalTick::new(end),
                    )
                    .unwrap(),
                    payload,
                }
            }
        })
        .collect()
}
fn snapshot(p: &PreparedIntervalProjection<u32>) -> Vec<(u8, u64, u64, u64, u64, u32)> {
    p.dispositions()
        .iter()
        .map(|d| match d {
            IntervalProjectionDisposition::Interval(v) => (
                0,
                v.musical_interval().start().as_u64(),
                v.musical_interval().end().as_u64(),
                v.start().as_u64(),
                v.end().as_u64(),
                *v.payload(),
            ),
            IntervalProjectionDisposition::Collapsed(v) => (
                1,
                v.musical_interval().start().as_u64(),
                v.musical_interval().end().as_u64(),
                v.position().as_u64(),
                v.position().as_u64(),
                *v.payload(),
            ),
            IntervalProjectionDisposition::Omitted(v) => (2, 0, 0, 0, 0, *v),
        })
        .collect()
}
#[test]
fn complete_projection_records_work_and_first_errors_match_original() {
    let cases = [
        vec![],
        vec![(0, 1, 1), (1, 2, 2), (0, 0, 3)],
        vec![(960, 1920, 1), (0, 960, 2), (0, 960, 3), (960, 961, 4)],
        vec![(0, 960, 1), (1 << 53, (1 << 53) + 1, 2)],
    ];
    for values in cases {
        for bpm in [120.0, 1e12, 0.1] {
            for cap in [0, values.len()] {
                for work in [0, 1, limits().work.get()] {
                    let cap = ProjectionLimits {
                        inputs: ProjectionInputCount::new(cap),
                        work: ProjectionWork::new(work),
                    };
                    match (
                        project_intervals(map(bpm), inputs(&values), cap),
                        original::project_intervals(map(bpm), inputs(&values), cap),
                    ) {
                        (Ok(actual), Ok(old)) => {
                            assert_eq!(snapshot(&actual), snapshot(&old));
                            assert_eq!(actual.work(), old.work());
                        }
                        (Err(actual), Err(old)) => assert_eq!(actual, old),
                        _ => panic!("projection outcome changed"),
                    }
                }
            }
        }
    }
    let mut state = 0x8546_1273_u32;
    for case in 0..400 {
        let mut values = Vec::new();
        for n in 0..case % 48 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let start = u64::from(state % 5000);
            let end = start + u64::from(state % 30);
            values.push((start, end, u32::try_from(n).unwrap()));
        }
        let bpm = if case % 2 == 0 { 120.0 } else { 1e12 };
        let actual = project_intervals(map(bpm), inputs(&values), limits()).unwrap();
        let old = original::project_intervals(map(bpm), inputs(&values), limits()).unwrap();
        assert_eq!(snapshot(&actual), snapshot(&old));
        assert_eq!(actual.work(), old.work());
    }
}
#[test]
fn sorted_observations_preserve_both_neighbors_duplicates_and_failed_contents() {
    let mut actual = OrderedPoints::prepare(ProjectionPointCount::new(1000)).unwrap();
    let mut old = original::OrderedPoints::default();
    for (tick, frame) in [
        (0, 0),
        (4, 40),
        (2, 20),
        (2, 10),
        (2, 30),
        (2, 10),
        (1, 9),
        (3, 9),
        (3, 40),
        (4, 39),
    ] {
        let tick = MusicalTick::new(tick);
        let frame = PlanPosition::new(frame);
        match (actual.record(tick, frame), old.record(tick, frame)) {
            (Ok(()), Ok(())) => {}
            (Err(PointError::Order(actual)), Err(old)) => assert_eq!(actual, old),
            _ => panic!("explicit duplicate/neighbor result changed"),
        }
        assert_eq!(
            actual.0,
            old.0
                .iter()
                .map(|(&tick, &frame)| (tick, frame))
                .collect::<Vec<_>>()
        );
    }
    let mut state = 0x7523_4126_u32;
    for _ in 0..3000 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let tick = MusicalTick::new(u64::from(state % 100));
        let frame = PlanPosition::new(u64::from((state >> 8) % 1000));
        let actual_result = actual.record(tick, frame);
        let old_result = old.record(tick, frame);
        match (actual_result, old_result) {
            (Ok(()), Ok(())) => {}
            (Err(PointError::Order(actual)), Err(old)) => assert_eq!(actual, old),
            _ => panic!("point result changed"),
        }
        assert_eq!(
            actual.0,
            old.0
                .iter()
                .map(|(&tick, &frame)| (tick, frame))
                .collect::<Vec<_>>()
        );
    }
    let mut full = OrderedPoints::prepare(ProjectionPointCount::new(1)).unwrap();
    full.record(MusicalTick::new(0), PlanPosition::new(0))
        .unwrap();
    assert!(matches!(
        full.record(MusicalTick::new(1), PlanPosition::new(1)),
        Err(PointError::Storage(TempoStorageError::Capacity(
            "projection points"
        )))
    ));
    assert_eq!(full.0, [(MusicalTick::ZERO, PlanPosition::ZERO)]);
}
#[derive(Debug)]
struct Tracked<'a> {
    id: usize,
    drops: &'a std::cell::Cell<usize>,
}
impl Drop for Tracked<'_> {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}
#[test]
fn projection_faults_move_nonclone_payloads_and_release_all_failed_owners() {
    for after in 0..4 {
        let drops = std::cell::Cell::new(0);
        let mut result = None;
        let tempo = map(120.0);
        let inputs: Vec<_> = (0..4)
            .map(|id| IntervalProjectionInput::Interval {
                interval: ProjectionInterval::new(MusicalTick::new(0), MusicalTick::new(960))
                    .unwrap(),
                payload: Tracked { id, drops: &drops },
            })
            .collect();
        let events = crate::tests::render_allocation::count_allocs(|| {
            result = Some(storage::faults::after(after, || {
                project_intervals(tempo, inputs, limits())
            }));
        });
        assert_eq!(events, if after == 0 { 2 } else { 4 });
        match result.unwrap() {
            Ok(projection) => {
                assert_eq!(drops.get(), 0);
                assert_eq!(
                    projection
                        .dispositions()
                        .iter()
                        .map(|v| match v {
                            IntervalProjectionDisposition::Interval(v) => v.payload().id,
                            _ => panic!("positive expected"),
                        })
                        .collect::<Vec<_>>(),
                    [0, 1, 2, 3]
                );
                drop(projection);
                assert_eq!(drops.get(), 4);
            }
            Err(IntervalProjectionError::Storage(TempoStorageError::Allocation(_))) => {
                assert_eq!(drops.get(), 4);
            }
            other => panic!("unexpected failure: {other:?}"),
        }
    }
    let drops = std::cell::Cell::new(0);
    let tempo = map(120.0);
    let inputs = vec![
        IntervalProjectionInput::Interval {
            interval: ProjectionInterval::new(MusicalTick::new(0), MusicalTick::new(960)).unwrap(),
            payload: Tracked {
                id: 0,
                drops: &drops,
            },
        },
        IntervalProjectionInput::Interval {
            interval: ProjectionInterval::new(
                MusicalTick::new(1 << 53),
                MusicalTick::new((1 << 53) + 1),
            )
            .unwrap(),
            payload: Tracked {
                id: 1,
                drops: &drops,
            },
        },
    ];
    let events = crate::tests::render_allocation::count_allocs(|| {
        assert!(matches!(
            project_intervals(tempo, inputs, limits()),
            Err(IntervalProjectionError::Tempo { .. })
        ))
    });
    assert_eq!(drops.get(), 2);
    assert_eq!(events, 6);
}

#[test]
fn projection_shape_layout_and_preallocation_error_precedence_are_explicit() {
    assert_eq!(
        IntervalProjectionStorageQuote::for_capacity::<u32>(ProjectionInputCount::new(usize::MAX)),
        Err(TempoStorageError::Layout)
    );
    assert_eq!(
        IntervalProjectionStorageQuote::for_shape::<u32>(
            ProjectionInputCount::new(0),
            ProjectionInputCount::new(1)
        ),
        Err(TempoStorageError::Capacity("positive projection inputs"))
    );
    let wrong = ProjectionLimits {
        inputs: ProjectionInputCount::new(0),
        work: ProjectionWork::new(0),
    };
    let values = [(0, 1, 1)];
    let tempo = map(120.0);
    assert_eq!(
        storage::faults::after(0, || project_intervals(tempo, inputs(&values), wrong)).unwrap_err(),
        original::project_intervals(map(120.0), inputs(&values), wrong).unwrap_err()
    );
}
