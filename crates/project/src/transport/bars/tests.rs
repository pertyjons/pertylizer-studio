use super::*;
use crate::transport::{BeatDenominator, BeatsPerBar};

fn meter(beats: u16, unit: u16) -> Meter {
    Meter {
        numerator: BeatsPerBar::try_from(beats).unwrap(),
        denominator: BeatDenominator::try_from(unit).unwrap(),
    }
}

/// 4/4 with changes of meter at these ticks.
fn bars(changes: &[(u64, u16, u16)]) -> SongBars {
    let changes: Vec<_> = (changes.iter())
        .map(|&(at, beats, unit)| MeterChange {
            at: SongTick::new(at),
            meter: meter(beats, unit),
        })
        .collect();
    SongBars::new(Meter::FOUR_FOUR, &changes)
}

#[test]
fn bars_follow_each_other_through_changes_of_meter() {
    // Two bars of 4/4, two of 3/4, then 7/8.
    let song = bars(&[(7680, 3, 4), (13_440, 7, 8)]);
    let starts = [0, 3840, 7680, 10_560, 13_440, 16_800, 20_160];
    for (index, pair) in (0..).zip(starts.windows(2)) {
        let bar = song.bar(index);
        assert_eq!([bar.start.as_u64(), bar.end.as_u64()], pair);
        for tick in [pair[0], pair[1] - 1] {
            assert_eq!(song.at(SongTick::new(tick)), bar);
        }
    }
    assert_eq!(song.bar(3).meter, meter(3, 4));
}

#[test]
fn a_change_inside_a_bar_cuts_it_off() {
    let song = bars(&[(5760, 3, 4)]);
    assert_eq!(song.bar(1).end, SongTick::new(5760));
    assert_eq!(song.bar(2).start, SongTick::new(5760));
    assert_eq!(song.position(SongTick::new(4800)), 1.5);
    let first = |tick| song.first_from(SongTick::new(tick)).index;
    assert_eq!([0, 1, 3840, 5759, 5760].map(first), [0, 1, 1, 2, 2]);
}

#[test]
fn a_change_at_the_start_replaces_the_first_meter() {
    assert_eq!(bars(&[(0, 3, 4)]).bar(1).start, SongTick::new(2880));
}

#[test]
fn a_time_is_read_as_bar_beat_and_ticks() {
    let song = bars(&[(3840, 7, 8)]);
    let place = |tick| {
        let place = song.place(SongTick::new(tick));
        (place.bar, place.beat, place.ticks)
    };
    assert_eq!(place(0), (0, 0, 0));
    assert_eq!(place(3839), (0, 3, 959));
    assert_eq!(place(3840), (1, 0, 0));
    // A beat of 7/8 is an eighth.
    assert_eq!(place(3840 + 6 * 480 + 5), (1, 6, 5));
    assert_eq!(place(3840 + 7 * 480), (2, 0, 0));
}

#[test]
fn the_next_beat_stops_at_a_change_of_meter() {
    let song = bars(&[(4000, 6, 8)]);
    let next = |tick| song.next_beat(SongTick::new(tick)).as_u64();
    assert_eq!([0, 959, 960].map(next), [960, 960, 1920]);
    assert_eq!([3840, 3999, 4000].map(next), [4000, 4000, 4480]);
}

#[test]
fn a_position_in_bars_is_a_time_and_back() {
    let song = bars(&[(3840, 3, 4)]);
    for (position, tick) in [(0., 0), (0.25, 960), (1., 3840), (2.5, 8160)] {
        assert_eq!(song.time(position), SongTick::new(tick));
        assert_eq!(song.position(SongTick::new(tick)), position);
    }
    assert_eq!(song.time(-3.), SongTick::new(0));
}

/// A file can have a beat that is no whole number of ticks, and a time that no song reaches.
#[test]
fn odd_meters_and_late_times_have_bars_too() {
    let song = bars(&[(3840, 5, 7), (100_000, 1, u16::MAX)]);
    for tick in (3000..120_000).step_by(37).chain([u64::MAX]) {
        let at = SongTick::new(tick);
        let (bar, place) = (song.at(at), song.place(at));
        assert!(bar.start <= at && place.bar == bar.index, "{tick}");
        assert!(song.next_beat(at) > at || tick == u64::MAX, "{tick}");
    }
}
