//! Clock segments and ordered observations.
use super::*;
use crate::{automation::SongTick, canonical_test_fixture as fixture, transport::TempoChange};
fn document(default: f64, changes: &[(u64, f64, TempoShape)]) -> ProjectDocument {
    let (mut data, assets) = fixture::fixture();
    data.transport.default_tempo = TempoBpm::try_from(default).unwrap();
    data.transport.tempo_changes = changes
        .iter()
        .map(|&(tick, bpm, shape)| TempoChange {
            at: SongTick::new(tick),
            bpm: TempoBpm::try_from(bpm).unwrap(),
            shape,
        })
        .collect();
    data.validate(&assets).unwrap()
}
fn point(tick: i128) -> ProjectClockPoint {
    ProjectClockPoint::at_tick(SignedSongTick::new(tick)).unwrap()
}
#[test]
fn a_clock_has_one_segment_per_tempo_and_refuses_more_than_its_capacity() {
    for ticks in [
        vec![],
        vec![0],
        vec![1],
        vec![0, 960],
        vec![1, 960],
        vec![0, 1, 2],
        vec![120, 240, 480],
    ] {
        for mask in 0..8 {
            for default in [3.34e-307, 120.0, 1e100] {
                let changes: Vec<_> = ticks
                    .iter()
                    .enumerate()
                    .map(|(i, &tick)| {
                        (
                            tick,
                            [60.0, 137.0, 240.0][i],
                            if mask & (1 << i) == 0 {
                                TempoShape::Step
                            } else {
                                TempoShape::LinearPeriod
                            },
                        )
                    })
                    .collect();
                let doc = document(default, &changes);
                // The default tempo needs its own segment unless a change replaces it.
                let count = ticks.len() + usize::from(ticks.first() != Some(&0));
                let clock =
                    |capacity| doc.prepare_project_note_clock(NoteClockSegmentCount::new(capacity));
                assert!(matches!(
                    clock(count - 1),
                    Err(NoteClockError::Capacity { .. })
                ));
                if let Ok(clock) = clock(count) {
                    assert_eq!(clock.segment_count(), NoteClockSegmentCount::new(count));
                } else {
                    assert_eq!(default, 3.34e-307);
                }
            }
        }
    }
}
#[test]
fn coordinate_and_time_failures_refuse_the_clock() {
    for changes in [
        vec![((1_u64 << 52) + 1, 90.0, TempoShape::Step)],
        vec![(1920, 90.0, TempoShape::Step)],
    ] {
        let doc = document(3.34e-307, &changes);
        for capacity in [0, 1, 2, 3] {
            let capacity = NoteClockSegmentCount::new(capacity);
            assert!(doc.prepare_project_note_clock(capacity).is_err());
        }
    }
}
fn permutations(values: &mut [usize], first: usize, visit: &mut impl FnMut(&[usize])) {
    if first == values.len() {
        visit(values);
        return;
    }
    for index in first..values.len() {
        values.swap(first, index);
        permutations(values, first + 1, visit);
        values.swap(first, index);
    }
}
#[test]
fn observations_in_any_order_refuse_changed_and_reversed_times() {
    permutations(&mut [0, 1, 2, 3, 4], 0, &mut |order| {
        let mut table = ClockSamples::default();
        for &index in order {
            let tick = i128::try_from(index).unwrap() - 2;
            let at = point(tick);
            let value = ProjectClockSeconds(f64::from(i32::try_from(tick).unwrap()));
            let other = ProjectClockSeconds(value.as_f64() + 0.25);
            assert!(table.record(at, value));
            assert!(table.record(at, value));
            assert!(!table.record(at, other));
            assert_eq!(table.get(at), Some(value));
        }
    });
    // Time must not run backwards between neighbours on either side.
    let mut table = ClockSamples::default();
    for (tick, value, accepted) in [
        (0, 0.0, true),
        (4, 4.0, true),
        (2, 5.0, false),
        (2, 2.0, true),
        (3, 1.0, false),
        (1, 3.0, false),
        (2, 3.0, false),
        (2, 2.0, true),
    ] {
        assert_eq!(
            table.record(point(tick), ProjectClockSeconds(value)),
            accepted,
            "tick {tick} value {value}"
        );
    }
}
#[test]
fn a_clock_keeps_its_tempo_and_refuses_a_placement_outside_its_range() {
    use crate::{occurrence::PlacementPass, timeline::Placement};
    let doc = document(120.0, &[]);
    let placement = doc.data().placements[0].id();
    let prepared = doc
        .prepare_project_note_clock(NoteClockSegmentCount::new(1))
        .unwrap();
    let mut data = doc.candidate();
    data.transport.default_tempo = TempoBpm::try_from(60.0).unwrap();
    let newer = data
        .validate(&crate::assets::CanonicalAssets::default())
        .unwrap();
    assert_eq!(prepared.seconds_at(point(960)).unwrap().as_f64(), 0.5);
    assert_eq!(
        newer
            .prepare_project_note_clock(NoteClockSegmentCount::new(1))
            .unwrap()
            .seconds_at(point(960))
            .unwrap()
            .as_f64(),
        1.0
    );
    let mut data = doc.candidate();
    let Placement::Pattern(placed) = &mut data.placements[0] else {
        panic!()
    };
    placed.start = SongTick::new((1_u64 << 52) + 1);
    let outside = data
        .validate(&crate::assets::CanonicalAssets::default())
        .unwrap();
    let result = outside.prepare_placement_note_clock(
        placement,
        PlacementPass::new(0),
        NoteClockSegmentCount::new(0),
    );
    assert!(matches!(
        result,
        Err(crate::note_placement_clock::PlacementNoteClockError::Clock(
            NoteClockError::Position { .. }
        ))
    ));
}
