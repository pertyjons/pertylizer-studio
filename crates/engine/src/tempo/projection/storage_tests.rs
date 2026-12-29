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
#[test]
fn sorted_observations_preserve_both_neighbors_duplicates_and_failed_contents() {
    // A repeated tick may move earlier, but frames never run backwards along the ticks.
    let mut points = OrderedPoints::prepare(ProjectionPointCount::new(8)).unwrap();
    for (tick, frame, accepted) in [
        (0, 0, true),
        (4, 40, true),
        (2, 20, true),
        (2, 10, true),
        (2, 30, false),
        (1, 11, false),
        (3, 9, false),
        (3, 41, false),
        (1, 9, true),
        (3, 40, true),
    ] {
        let result = points.record(MusicalTick::new(tick), PlanPosition::new(frame));
        assert_eq!(result.is_ok(), accepted, "tick {tick} frame {frame}");
    }
    assert_eq!(
        points.0,
        [(0, 0), (1, 9), (2, 10), (3, 40), (4, 40)]
            .map(|(tick, frame)| (MusicalTick::new(tick), PlanPosition::new(frame)))
    );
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
}
