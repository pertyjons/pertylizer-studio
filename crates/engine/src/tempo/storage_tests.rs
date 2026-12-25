use super::*;
use crate::quantities::{PreparedBytes, SampleRate};
type SegmentBits = (u64, u64, u64, Option<(u64, u64)>);
fn bits(map: &TempoMap) -> Vec<SegmentBits> {
    map.segments
        .iter()
        .map(|s| {
            (
                s.start_tick,
                s.bpm.as_f64().to_bits(),
                s.start_seconds.to_bits(),
                s.ramp.map(|r| (r.end_tick, r.end_bpm.as_f64().to_bits())),
            )
        })
        .collect()
}
fn compare(initial: Bpm, changes: &[TempoChange]) {
    let rate = SampleRate::new(48_000.0).unwrap();
    match (
        TempoMap::new(initial, changes, rate),
        original::construct(initial, changes, rate),
    ) {
        (Ok(new), Ok(old)) => {
            assert_eq!(bits(&new), bits(&old));
            for tick in (0..600).step_by(7).chain([1 << 53, (1 << 53) + 1]) {
                assert_eq!(
                    new.position_of(MusicalTick::new(tick)),
                    old.position_of(MusicalTick::new(tick))
                );
            }
            for change in changes {
                for tick in [
                    change.tick().as_u64().saturating_sub(1),
                    change.tick().as_u64(),
                    change.tick().as_u64() + 1,
                ] {
                    assert_eq!(
                        new.position_of(MusicalTick::new(tick)),
                        old.position_of(MusicalTick::new(tick))
                    );
                }
            }
        }
        (Err(new), Err(old)) => assert_eq!(new, old),
        _ => panic!("tempo constructor changed acceptance"),
    }
}
#[test]
fn complete_tempo_segment_bits_queries_and_first_errors_match_frozen_constructor() {
    let tempo = |v| Bpm::new(v).unwrap();
    for initial in [tempo(0.1), tempo(120.0), tempo(f64::MAX), tempo(1e-200)] {
        compare(initial, &[]);
        compare(initial, &[TempoChange::ramp(MusicalTick::ZERO, initial)]);
        compare(
            initial,
            &[
                TempoChange::step(MusicalTick::new(4), tempo(120.0)),
                TempoChange::ramp(MusicalTick::new(4), tempo(90.0)),
            ],
        );
        compare(
            initial,
            &[TempoChange::step(MusicalTick::new((1 << 53) + 1), initial)],
        );
        compare(
            initial,
            &[
                TempoChange::ramp(MusicalTick::ZERO, initial),
                TempoChange::step(MusicalTick::new(960), tempo(240.0)),
            ],
        );
    }
    let mut state = 0x5473_1286_u32;
    for case in 0..400 {
        let mut changes = Vec::new();
        let mut tick = if case % 2 == 0 { 0 } else { 1 };
        for index in 0..case % 32 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let bpm = tempo(20.0 + f64::from(state % 2000) / 7.0);
            if index > 0 {
                tick += u64::from(state % 99) + 1;
            }
            changes.push(if state & 1 == 0 {
                TempoChange::step(MusicalTick::new(tick), bpm)
            } else {
                TempoChange::ramp(MusicalTick::new(tick), bpm)
            });
        }
        compare(tempo(120.0), &changes);
    }
}
#[test]
fn tempo_reservation_faults_release_scratch_and_preserve_validation_precedence() {
    let bpm = Bpm::new(120.0).unwrap();
    let rate = SampleRate::new(48_000.0).unwrap();
    for count in [0, 1, 2, 32, 1024] {
        for start in [0, 1] {
            let changes: Vec<_> = (0..count)
                .map(|n| {
                    TempoChange::ramp(MusicalTick::new(u64::try_from(n + start).unwrap()), bpm)
                })
                .collect();
            assert_eq!(
                crate::tests::render_allocation::count_allocs(|| {
                    let _quote = TempoMapStorageQuote::for_changes(&changes).unwrap();
                }),
                0
            );
            for after in 0..2 {
                let events = crate::tests::render_allocation::count_allocs(|| {
                    assert!(matches!(
                        storage::faults::after(after, || TempoMap::new(bpm, &changes, rate)),
                        Err(TempoError::Storage(TempoStorageError::Allocation(_)))
                    ));
                });
                assert_eq!(events, u64::try_from(after * 2).unwrap());
            }
        }
    }
    let invalid = [
        TempoChange::step(MusicalTick::new(2), bpm),
        TempoChange::step(MusicalTick::new(1), bpm),
    ];
    assert_eq!(
        storage::faults::after(0, || TempoMap::new(bpm, &invalid, rate)).unwrap_err(),
        original::construct(bpm, &invalid, rate).unwrap_err()
    );
}
#[test]
fn real_array_helpers_refuse_allocator_layout_grant_and_insert_faults() {
    // The same helpers serve TempoChange, Segment, observation and disposition arrays.
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        storage::reserve::<u64>(usize::MAX, "layout"),
        Err(TempoStorageError::Layout)
    );
    assert_eq!(
        storage::add(
            PreparedBytes::measured(u64::MAX),
            PreparedBytes::measured(1)
        ),
        Err(TempoStorageError::Layout)
    );
    super::storage::test_reservation_faults(failure);
    let mut out = storage::reserve(1, "fill").unwrap();
    assert_eq!(
        storage::insert(&mut out, 1, 1u64, "bad index"),
        Err(TempoStorageError::Capacity("bad index"))
    );
    storage::push(&mut out, 1, "fill").unwrap();
    assert_eq!(
        storage::push(&mut out, 2, "full"),
        Err(TempoStorageError::Capacity("full"))
    );
    assert_eq!(
        storage::insert(&mut out, 0, 2, "full"),
        Err(TempoStorageError::Capacity("full"))
    );
    assert_eq!(out, [1]);
}
