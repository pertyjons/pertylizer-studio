use super::*;
use crate::{components::interval::IntervalGrid, document::Error};
use perty_project::transport::{Meter, MeterChange};

/// Two bars of 4/4, then 3/4.
fn song() -> Result<SongBars, Error> {
    let change = MeterChange {
        at: SongTick::new(7680),
        meter: crate::app::arrangement::meter::parse("3/4")?,
    };
    Ok(SongBars::new(Meter::FOUR_FOUR, &[change]))
}

#[test]
fn a_time_is_named_by_its_bar() -> Result<(), Error> {
    let bars = song()?;
    assert_eq!(label(&bars, SongTick::new(7680 + 2880 + 965)), "4.2.005");
    let between = |start, length| interval(&bars, SongTick::new(start), length);
    assert_eq!(between(0, 7680), "1.1.000 → 3.1.000  ·  2 bars");
    assert_eq!(between(7680, 2880), "3.1.000 → 4.1.000  ·  1 bar");
    assert_eq!(between(7680, 3840), "3.1.000 → 4.2.000  ·  3840 ticks");
    // From the second beat of four to the second of three.
    assert_eq!(between(4800, 3840), "2.2.000 → 3.2.000  ·  3840 ticks");
    Ok(())
}

#[test]
fn a_typed_number_gives_the_time_that_it_was_read_from() -> Result<(), Error> {
    let bars = song()?;
    for tick in 0..12_000 {
        let at = SongTick::new(tick);
        let typed = number(bars.position(at)).parse()?;
        assert_eq!(bars.time(typed), at);
    }
    // The longest bar that can be typed.
    let long = SongBars::new(crate::app::arrangement::meter::parse("64/1")?, &[]);
    for tick in [1, 122_881, 245_759] {
        let at = SongTick::new(tick);
        assert_eq!(long.time(number(long.position(at)).parse()?), at);
    }
    Ok(())
}

#[test]
fn the_bars_in_view_follow_each_other() -> Result<(), Error> {
    let bars = song()?;
    let grid = IntervalGrid::default();
    let body = pert_ui::Rect::new(0., 0., 400., 40.)?;
    grid.sheet(Some(body), 16, 1, 40., 4)?;
    let shown = |grid: &IntervalGrid| -> Result<Vec<_>, Error> {
        let cells = cells(&bars, grid.get().ok_or("grid")?);
        Ok((cells.iter())
            .map(|cell| (cell.label.clone(), cell.start, cell.beat))
            .collect())
    };
    let bar = |number, start, beat: f64| (format!("Bar {number}"), start, beat);
    assert_eq!(
        shown(&grid)?,
        [
            bar(1, 0., 0.25),
            bar(2, 1., 0.25),
            bar(3, 2., 0.25),
            bar(4, 2.75, 0.25),
            bar(5, 3.5, 0.25)
        ]
    );
    // A bar that begins out of view is there too.
    grid.jump(3.)?;
    assert_eq!(shown(&grid)?[0], bar(4, 2.75, 0.25));
    // Bars that cannot be told apart are left out, and the rest keep their place.
    grid.sheet(Some(body), 4000, 1, 40., 4000)?;
    let shown = shown(&grid)?;
    assert!(shown.len() < 140, "{}", shown.len());
    assert!(
        shown
            .windows(2)
            .all(|pair| pair[1].1 - pair[0].1 >= 30. - 0.01)
    );
    Ok(())
}

#[test]
fn a_time_goes_to_the_same_place_in_another_bar() -> Result<(), Error> {
    let bars = song()?;
    let to = |at, bar| carried(&bars, SongTick::new(at), bar).as_u64();
    assert_eq!([to(960, 1), to(960, 2), to(8640, 0)], [4800, 8640, 960]);
    // A bar of 3/4 has no fourth beat.
    assert_eq!(to(2880, 2), 7680);
    Ok(())
}
