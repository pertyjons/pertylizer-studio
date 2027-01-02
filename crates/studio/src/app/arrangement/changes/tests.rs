use super::*;
use crate::app::arrangement::meter;
use perty_project::transport::{TempoBpm, TempoShape};

fn point(beats: u64, bpm: f64, shape: TempoShape) -> Result<TempoChange, Error> {
    Ok(TempoChange {
        at: SongTick::new(beats * SongTick::TICKS_PER_QUARTER),
        bpm: TempoBpm::try_from(bpm)?,
        shape,
    })
}

#[test]
fn a_new_point_keeps_the_tempo_that_is_heard() -> Result<(), Error> {
    use TempoShape::{LinearPeriod, Step};
    let song = [
        point(0, 120., Step)?,
        point(4, 60., LinearPeriod)?,
        point(8, 120., Step)?,
    ];
    for (beats, bpm, shape, index) in [
        (2, 120., Step, 1),
        // Halfway the beat is three quarters of a second.
        (6, 80., LinearPeriod, 2),
        (20, 120., Step, 3),
    ] {
        let mut points = song.to_vec();
        let added = point(beats, bpm, shape)?;
        assert_eq!(take(&mut points, added.at)?, (index, true));
        assert_eq!(points[index], added);
        assert_eq!(take(&mut points, added.at)?, (index, false));
        assert_eq!(points.len(), 4);
    }
    Ok(())
}

#[test]
fn a_point_stays_between_its_neighbours() -> Result<(), Error> {
    let bars = SongBars::default();
    let mut points = vec![
        point(0, 120., TempoShape::Step)?,
        point(4, 90., TempoShape::Step)?,
        point(8, 120., TempoShape::Step)?,
    ];
    for (to, expected) in [(7, 7), (2, 2), (12, 7), (0, 1), (8, 7)] {
        let to = point(to, 90., TempoShape::Step)?.at;
        place(&mut points, 1, to, &bars);
        assert_eq!(points[1], point(expected, 90., TempoShape::Step)?);
    }
    // The first tempo stays at the start, and the last one has nothing behind it.
    place(&mut points, 0, SongTick::new(960), &bars);
    assert_eq!(points[0].at, SongTick::new(0));
    let late = point(100, 120., TempoShape::Step)?.at;
    place(&mut points, 2, late, &bars);
    assert_eq!(points[2].at, late);
    Ok(())
}

fn meters(changes: &[(u64, &str)]) -> Result<Vec<MeterChange>, Error> {
    (changes.iter())
        .map(|&(at, text)| {
            Ok(MeterChange {
                at: SongTick::new(at),
                meter: meter::parse(text)?,
            })
        })
        .collect()
}

/// One bar of 4/4, two of 3/4 and then 7/8.
#[test]
fn a_meter_moves_by_the_bars_that_the_others_make() -> Result<(), Error> {
    let song = meters(&[(0, "4/4"), (3840, "3/4"), (9600, "7/8")])?;
    let bars = SongBars::new(song[0].meter, &song);
    let moved = |index, to| {
        let mut points = song.clone();
        let bars = MeterChange::bars(&points, index, &bars);
        let to = Step::Bar.nearest(&bars, SongTick::new(to));
        place(&mut points, index, to, &bars);
        points[index].at.as_u64()
    };
    // Without the change to 3/4 there are two bars of 4/4 and a part of one before 7/8.
    assert_eq!(
        [0, 7000, 9000, 20_000].map(|to| moved(1, to)),
        [3840, 7680, 7680, 7680]
    );
    // Without 7/8, bars of 3/4 go on.
    assert_eq!(
        [0, 6000, 13_000].map(|to| moved(2, to)),
        [6720, 6720, 12_480]
    );
    assert_eq!(moved(0, 9000), 0);
    Ok(())
}

#[test]
fn a_new_meter_is_the_one_before_it() -> Result<(), Error> {
    let mut song = meters(&[(0, "4/4"), (3840, "3/4")])?;
    assert_eq!(take(&mut song, SongTick::new(6720))?, (2, true));
    assert_eq!(song, meters(&[(0, "4/4"), (3840, "3/4"), (6720, "3/4")])?);
    Ok(())
}

#[test]
fn beats_and_bars_are_found_from_a_time() -> Result<(), Error> {
    let bars = SongBars::new(meter::parse("7/8")?, &[]);
    let near = |step: Step, at| step.nearest(&bars, SongTick::new(at)).as_u64();
    assert_eq!(
        [239, 240, 3359].map(|at| near(Step::Beat, at)),
        [0, 480, 3360]
    );
    assert_eq!([1679, 1680].map(|at| near(Step::Bar, at)), [0, 3360]);
    Ok(())
}
