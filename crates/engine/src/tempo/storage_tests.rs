use super::*;
use crate::quantities::{PreparedBytes, SampleRate};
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
    assert!(!matches!(
        storage::faults::after(0, || TempoMap::new(bpm, &invalid, rate)),
        Ok(_) | Err(TempoError::Storage(_))
    ));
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
