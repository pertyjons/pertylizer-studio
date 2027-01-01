//! Several points of a lane, selected and edited together.
use super::*;
use pert_ui::{KeyChord, Modifiers};

fn place(lab: &Lab, across: f32, value: f32) -> Result<Point, Failure> {
    at(lab, SONG, arrangement::LEFT, across, value)
}

/// A volume lane with a point at each half bar, from the first to the fifth. The sheet
/// shows four bars.
fn drawn() -> Result<Lab, Failure> {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    for (index, value) in [0.2, 0.4, 0.6, 0.4, 0.2].into_iter().enumerate() {
        let place = place(&lab, 0.125 * (index + 1) as f32, value)?;
        Driver::new(&mut lab.ui).click_at(place)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    assert_eq!(times(&lab)?, [1, 2, 3, 4, 5]);
    Ok(lab)
}

fn points_of(lab: &Lab) -> Result<Vec<(u64, f32)>, Failure> {
    Ok(values(&lanes(lab, 0)?[0]))
}

/// The times of the points in half bars.
fn times(lab: &Lab) -> Result<Vec<u64>, Failure> {
    let half = BAR.as_u64() / 2;
    let times = points_of(lab)?.into_iter().map(|(at, _)| {
        assert_eq!(at % half, 0);
        at / half
    });
    Ok(times.collect())
}

fn selected(lab: &Lab) -> Result<Vec<bool>, Failure> {
    let shown = shown(lab, SONG, "selected")?;
    Ok(shown
        .iter()
        .map(|value| *value == Value::Bool(true))
        .collect())
}

/// Does something with Shift held, which the window reports, as after any key chord.
fn shifted(lab: &mut Lab, act: impl FnOnce(&mut Lab) -> TestResult) -> TestResult {
    lab.ui.native_modifiers(Modifiers {
        shift: true,
        ..Modifiers::default()
    })?;
    act(lab)?;
    lab.ui.native_modifiers(Modifiers::default())?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

/// Draws a rectangle from one place on the curve to another.
fn band(lab: &mut Lab, from: (f32, f32), to: (f32, f32)) -> TestResult {
    let (from, to) = (place(lab, from.0, from.1)?, place(lab, to.0, to.1)?);
    shifted(lab, |lab| {
        Driver::new(&mut lab.ui).drag(from, to)?;
        Ok(())
    })
}

fn chord(lab: &mut Lab, letter: char, code: KeyCode) -> TestResult {
    Driver::new(&mut lab.ui).chord(KeyChord::primary(letter), code)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

#[test]
fn a_rectangle_and_shift_clicks_select_points() -> TestResult {
    let mut lab = drawn()?;
    let before = lab.revision();
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    band(&mut lab, (0.2, 0.9), (0.55, 0.3))?;
    assert_eq!(selected(&lab)?, [false, true, true, true, false]);
    // A low rectangle adds the first point, and a click takes the middle one away.
    band(&mut lab, (0.05, 0.3), (0.2, 0.05))?;
    let middle = place(&lab, 0.375, 0.6)?;
    shifted(&mut lab, |lab| {
        Driver::new(&mut lab.ui).click_at(middle)?;
        Ok(())
    })?;
    assert_eq!(selected(&lab)?, [true, true, false, true, false]);
    chord(&mut lab, 'a', KeyCode::KeyA)?;
    assert_eq!(selected(&lab)?, [true; 5]);
    // A click on one of them selects it alone.
    Driver::new(&mut lab.ui).click_at(middle)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(selected(&lab)?, [false, false, true, false, false]);
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(selected(&lab)?, [false; 5]);
    assert_eq!(lab.revision(), before, "selecting is no edit");
    Ok(())
}

#[test]
fn selected_points_move_and_go_together() -> TestResult {
    let mut lab = drawn()?;
    let original = points_of(&lab)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    band(&mut lab, (0.45, 0.9), (0.7, 0.1))?;
    let (from, to) = (place(&lab, 0.5, 0.4)?, place(&lab, 0.75, 0.6)?);
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(times(&lab)?, [1, 2, 3, 6, 7]);
    let moved = points_of(&lab)?;
    for (index, value) in [(3, 0.6), (4, 0.4)] {
        assert!((moved[index].1 - value).abs() < 0.03, "{moved:?}");
    }
    assert_eq!(selected(&lab)?, [false, false, false, true, true]);
    // One step puts both back, and nothing is left half selected.
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(points_of(&lab)?, original);
    assert_eq!(selected(&lab)?, [false; 5]);

    // The arrow keys move them as well, no further than the point before them.
    band(&mut lab, (0.45, 0.9), (0.7, 0.1))?;
    for _ in 0..10 {
        Driver::new(&mut lab.ui).key(KeyCode::ArrowLeft)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    let nudged = points_of(&lab)?;
    let half = BAR.as_u64() / 2;
    assert_eq!(nudged[3].0, 3 * half + STEP.as_u64());
    assert_eq!(nudged[4].0 - nudged[3].0, half);
    choose(&mut lab, SONG, "point-shape", "Hold")?;
    let curves = lanes(&lab, 0)?[0].points.clone();
    for (index, point) in curves.iter().enumerate() {
        assert_eq!(point.curve == AutomationCurve::Step, index >= 3, "{index}");
    }
    let remove = part(&lab, SONG, "remove-point")?;
    crate::app::tests::unfold(&mut lab.ui, &remove)?;
    Driver::new(&mut lab.ui).click(&remove)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(times(&lab)?, [1, 2, 3]);
    Ok(())
}

#[test]
fn copied_points_land_at_the_pointer() -> TestResult {
    let mut lab = drawn()?;
    let original = points_of(&lab)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    band(&mut lab, (0.1, 0.9), (0.4, 0.1))?;
    chord(&mut lab, 'c', KeyCode::KeyC)?;
    let line = status_of(&mut lab, SONG, "placement-status")?;
    assert_eq!(line, "Copied 3 points");
    // They cover the last point there, and leave the one before them.
    let there = place(&lab, 0.625, 0.9)?;
    pointer(&mut lab.ui, there, PointerKind::Move)?;
    chord(&mut lab, 'v', KeyCode::KeyV)?;
    assert_eq!(times(&lab)?, [1, 2, 3, 4, 5, 6, 7]);
    let pasted = points_of(&lab)?;
    for (from, to) in original.iter().zip(&pasted[4..]) {
        assert_eq!(from.1, to.1);
    }
    assert_eq!(
        selected(&lab)?,
        [false, false, false, false, true, true, true]
    );
    lab.history(KeyChord::primary('z'))?;
    assert_eq!(points_of(&lab)?, original);
    Ok(())
}

/// A group that is already as far as it can go stays selected after a drag.
#[test]
fn a_drag_that_is_stopped_keeps_the_selection() -> TestResult {
    let mut lab = arranged()?;
    add(&mut lab, SONG, ("track", "Track"), "Volume")?;
    for across in [0.001, 0.25] {
        let place = place(&lab, across, 0.5)?;
        Driver::new(&mut lab.ui).click_at(place)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    chord(&mut lab, 'a', KeyCode::KeyA)?;
    let before = lab.revision();
    let (from, to) = (place(&lab, 0.25, 0.5)?, place(&lab, 0.1, 0.5)?);
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(lab.revision(), before);
    assert_eq!(selected(&lab)?, [true, true]);
    Ok(())
}

/// The keyboard follows to a lane that is added or chosen.
#[test]
fn points_are_copied_to_a_lane_without_a_click_on_it() -> TestResult {
    let mut lab = drawn()?;
    chord(&mut lab, 'a', KeyCode::KeyA)?;
    chord(&mut lab, 'c', KeyCode::KeyC)?;
    let there = place(&lab, 0.125, 0.9)?;
    add(&mut lab, SONG, ("track", "Track"), "Pan")?;
    let curve = part(&lab, SONG, "automation-curve")?;
    assert_eq!(lab.ui.focused().as_ref(), Some(&curve));
    pointer(&mut lab.ui, there, PointerKind::Move)?;
    chord(&mut lab, 'v', KeyCode::KeyV)?;
    let drawn = lanes(&lab, 0)?;
    assert_eq!(values(&drawn[1]), values(&drawn[0]));

    Driver::new(&mut lab.ui).key(KeyCode::Delete)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(lanes(&lab, 0)?[1].points.is_empty());
    choose(&mut lab, SONG, "automation-lane", "Track → Volume")?;
    choose(&mut lab, SONG, "automation-lane", "Track → Pan")?;
    assert_eq!(lab.ui.focused().as_ref(), Some(&curve));
    pointer(&mut lab.ui, there, PointerKind::Move)?;
    chord(&mut lab, 'v', KeyCode::KeyV)?;
    let drawn = lanes(&lab, 0)?;
    assert_eq!(values(&drawn[1]), values(&drawn[0]));
    Ok(())
}

/// The last place of a pattern lies on the edge of the sheet.
#[test]
fn a_rectangle_reaches_the_end_of_a_pattern() -> TestResult {
    let mut lab = patterned()?;
    add(&mut lab, NOTES, ("track", "Track"), "Volume")?;
    let place = |lab: &Lab, across, value| at(lab, NOTES, crate::app::roll::LEFT, across, value);
    let (from, to) = (place(&lab, 0.8, 0.5)?, place(&lab, 1.2, 0.5)?);
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    let (from, to) = (place(&lab, 0.9, 0.9)?, place(&lab, 1.05, 0.1)?);
    shifted(&mut lab, |lab| {
        Driver::new(&mut lab.ui).drag(from, to)?;
        Ok(())
    })?;
    assert_eq!(shown(&lab, NOTES, "selected")?, [Value::Bool(true)]);
    Ok(())
}
