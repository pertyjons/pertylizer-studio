//! Actual constructor bytes, independent of unit-test frozen oracles and allocation-event guard.
use perty_engine::{
    quantities::SampleRate,
    tempo::{
        Bpm, MusicalTick, TempoChange, TempoMap, TempoMapStorageQuote,
        projection::{
            IntervalProjectionDisposition as Output, IntervalProjectionError,
            IntervalProjectionInput as Input, IntervalProjectionStorageQuote, ProjectionInputCount,
            ProjectionInterval, ProjectionLimits, ProjectionWork, project_intervals,
        },
    },
};
fn rate() -> SampleRate {
    SampleRate::new(48_000.0).unwrap()
}
fn map() -> TempoMap {
    TempoMap::new(Bpm::new(120.0).unwrap(), &[], rate()).unwrap()
}
fn limits() -> ProjectionLimits {
    ProjectionLimits {
        inputs: ProjectionInputCount::new(10_000),
        work: ProjectionWork::new(100_000),
    }
}
#[test]
fn public_tempo_constructor_peak_and_retained_arrays_fit_allocation_free_quote() {
    let bpm = Bpm::new(120.0).unwrap();
    for count in [0, 1, 2, 32, 1024] {
        for start in [0, 1] {
            let changes: Vec<_> = (0..count)
                .map(|n| {
                    TempoChange::ramp(MusicalTick::new(u64::try_from(n + start).unwrap()), bpm)
                })
                .collect();
            let mut quote = None;
            let q = allocation_counter::measure(|| {
                quote = Some(TempoMapStorageQuote::for_changes(&changes).unwrap());
            });
            assert_eq!(q.count_total, 0);
            let quote = quote.unwrap();
            let mut result = None;
            let info = allocation_counter::measure(|| {
                result = Some(TempoMap::new(bpm, &changes, rate()).unwrap());
            });
            let map = result.unwrap();
            assert!(info.bytes_max <= quote.construction_backing_bound().get());
            assert_eq!(
                u64::try_from(info.bytes_current).unwrap(),
                map.storage_backing_bytes().unwrap().get()
            );
            assert_eq!(
                map.storage_backing_bytes().unwrap(),
                quote.retained_backing_bound()
            );
        }
    }
    let invalid = [
        TempoChange::step(MusicalTick::new(2), bpm),
        TempoChange::step(MusicalTick::new(1), bpm),
    ];
    let info =
        allocation_counter::measure(|| assert!(TempoMap::new(bpm, &invalid, rate()).is_err()));
    assert_eq!(info.count_total, 0);
}
#[test]
fn public_projection_additional_arrays_fit_quote_with_separately_charged_input_capacity() {
    for count in [0, 1, 2, 64, 1024] {
        for omitted in [false, true] {
            let mut inputs = Vec::with_capacity(count + 3);
            for n in 0..count {
                inputs.push(if omitted {
                    Input::Omitted(u32::try_from(n).unwrap())
                } else {
                    Input::Interval {
                        interval: ProjectionInterval::new(
                            MusicalTick::new(u64::try_from(n % 10).unwrap()),
                            MusicalTick::new(u64::try_from(n % 10 + 1).unwrap()),
                        )
                        .unwrap(),
                        payload: u32::try_from(n).unwrap(),
                    }
                });
            }
            let input_bytes = u64::try_from(inputs.capacity() * size_of::<Input<u32>>()).unwrap();
            let tempo = map();
            let inherited = tempo.storage_backing_bytes().unwrap();
            let mut quote = None;
            let q = allocation_counter::measure(|| {
                quote = Some(IntervalProjectionStorageQuote::for_inputs(&inputs).unwrap());
            });
            assert_eq!(q.count_total, 0);
            let quote = quote.unwrap();
            let conservative = IntervalProjectionStorageQuote::for_capacity::<u32>(
                ProjectionInputCount::new(count),
            )
            .unwrap();
            assert!(
                quote.construction_backing_bound() <= conservative.construction_backing_bound()
            );
            let mut result = None;
            let info = allocation_counter::measure(|| {
                result = Some(project_intervals(tempo, inputs, limits()).unwrap());
            });
            let result = result.unwrap();
            assert!(info.bytes_max <= quote.construction_backing_bound().get());
            // Deallocation of the inherited caller input is tracked even though its allocation preceded the measure.
            assert_eq!(
                info.bytes_current + i64::try_from(input_bytes).unwrap(),
                i64::try_from(result.disposition_backing_bytes().unwrap().get()).unwrap()
            );
            assert_eq!(
                result.disposition_backing_bytes().unwrap(),
                quote.retained_backing_bound()
            );
            assert_eq!(
                result.tempo_map().storage_backing_bytes().unwrap(),
                inherited
            );
        }
    }
}
#[derive(Debug)]
struct Tracked<'a> {
    drops: &'a std::cell::Cell<usize>,
}
impl Drop for Tracked<'_> {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}
#[test]
fn semantic_projection_failure_drops_both_new_and_inherited_owners_without_cloning_payloads() {
    let drops = std::cell::Cell::new(0);
    let info = allocation_counter::measure(|| {
        let inputs = vec![
            Input::Interval {
                interval: ProjectionInterval::new(MusicalTick::new(0), MusicalTick::new(960))
                    .unwrap(),
                payload: Tracked { drops: &drops },
            },
            Input::Interval {
                interval: ProjectionInterval::new(
                    MusicalTick::new(1 << 53),
                    MusicalTick::new((1 << 53) + 1),
                )
                .unwrap(),
                payload: Tracked { drops: &drops },
            },
        ];
        assert!(matches!(
            project_intervals(map(), inputs, limits()),
            Err(IntervalProjectionError::Tempo { .. })
        ));
    });
    assert_eq!(drops.get(), 2);
    assert_eq!(info.bytes_current, 0);
    let info = allocation_counter::measure(|| {
        let inputs = vec![
            Input::Omitted(Tracked { drops: &drops }),
            Input::Interval {
                interval: ProjectionInterval::new(MusicalTick::new(0), MusicalTick::new(960))
                    .unwrap(),
                payload: Tracked { drops: &drops },
            },
        ];
        let result = project_intervals(map(), inputs, limits()).unwrap();
        assert!(matches!(
            result.dispositions(),
            [Output::Omitted(_), Output::Interval(_)]
        ));
        assert_eq!(drops.get(), 2);
        drop(result);
    });
    assert_eq!(drops.get(), 4);
    assert_eq!(info.bytes_current, 0);
}

#[test]
fn borrowed_tempo_tick_shape_matches_slice_quotation_without_materializing_changes() {
    for count in [0, 1, 2, 32, 1024] {
        for offset in [0, 1] {
            let changes: Vec<_> = (0..count)
                .map(|i| {
                    TempoChange::step(
                        MusicalTick::new(u64::try_from(i + offset).unwrap()),
                        Bpm::new(120.0).unwrap(),
                    )
                })
                .collect();
            let info = allocation_counter::measure(|| {
                assert_eq!(
                    TempoMapStorageQuote::for_changes(&changes).unwrap(),
                    TempoMapStorageQuote::for_change_ticks(
                        changes.iter().copied().map(TempoChange::tick)
                    )
                    .unwrap()
                );
            });
            assert_eq!(info.count_total, 0);
        }
    }
}
