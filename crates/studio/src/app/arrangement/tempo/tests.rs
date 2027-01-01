use super::{
    gesture::{beat, place, take},
    *,
};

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
    let mut points = vec![
        point(0, 120., TempoShape::Step)?,
        point(4, 90., TempoShape::Step)?,
        point(8, 120., TempoShape::Step)?,
    ];
    for (to, expected) in [(7, 7), (8, 7), (12, 7), (0, 7), (1, 1)] {
        place(&mut points, 1, point(to, 90., TempoShape::Step)?.at);
        assert_eq!(points[1], point(expected, 90., TempoShape::Step)?);
    }
    // The first tempo stays at the start, and the last one has nothing behind it.
    place(&mut points, 0, SongTick::new(960));
    assert_eq!(points[0].at, SongTick::new(0));
    place(&mut points, 2, beat(25.1));
    assert_eq!(points[2].at, point(100, 120., TempoShape::Step)?.at);
    Ok(())
}
