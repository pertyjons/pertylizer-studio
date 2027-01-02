//! Changing the meter of the song in the row above the tracks.
use super::{
    sections::{BAR, Checked, arranged, below, click_at, drag_to, key, menu_open, open_edited},
    *,
};
use crate::app::arrangement;

/// A place in the row, in whole notes from the start of the song. Four are in view.
fn place(lab: &Lab, at: f32) -> Checked<Point> {
    below(lab, at, arrangement::TOP + 11.)
}

fn click(lab: &mut Lab, at: f32, button: PointerButton) -> TestResult {
    let at = place(lab, at)?;
    click_at(lab, at, button)
}

fn meters(lab: &Lab) -> Vec<(u64, String)> {
    let snapshot = lab.snapshot();
    let points = snapshot.document().data().transport.meter_points();
    (points.iter())
        .map(|point| (point.at.as_u64(), arrangement::meter::label(point.meter)))
        .collect()
}

fn of<const N: usize>(all: [(u64, &str); N]) -> Vec<(u64, String)> {
    all.map(|(at, meter)| (at, meter.to_owned())).into()
}

fn undo(lab: &mut Lab) -> TestResult {
    lab.history(pert_ui::KeyChord::primary('z'))
}

fn type_over(lab: &mut Lab, text: &str) -> TestResult {
    let mut driver = Driver::new(&mut lab.ui);
    driver.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.type_text(text)?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    Ok(())
}

/// The song in 4/4, with bars of 3/4 from the second one.
fn waltz() -> Checked<Lab> {
    let mut lab = arranged()?;
    lab.click("meter-row")?;
    click(&mut lab, 1.5, PointerButton::Primary)?;
    key(&mut lab, KeyCode::F2)?;
    type_over(&mut lab, "3/4")?;
    assert_eq!(meters(&lab), of([(0, "4/4"), (BAR, "3/4")]));
    Ok(lab)
}

#[test]
fn a_meter_is_added_moved_and_removed() -> TestResult {
    let mut lab = arranged()?;
    let revision = lab.revision();
    lab.click("meter-row")?;
    assert_eq!(lab.revision(), revision);
    // A new one begins the bar under the pointer, and changes nothing yet.
    click(&mut lab, 1.9, PointerButton::Primary)?;
    assert_eq!(meters(&lab), of([(0, "4/4"), (BAR, "4/4")]));
    undo(&mut lab)?;
    // It can be dragged in the same go, and stays in the bar under the pointer.
    for (to, bar) in [(2.3, 2), (3.1, 3)] {
        let (from, to) = (place(&lab, 2.9)?, place(&lab, to)?);
        drag_to(&mut lab, from, to)?;
        assert_eq!(meters(&lab)[1].0, bar * BAR);
        undo(&mut lab)?;
    }

    let mut lab = waltz()?;
    let waltz = meters(&lab);
    assert_eq!(lab.session.bars.get()?.bar(2).start.as_u64(), BAR + 2880);
    // It moves by the bars that there are without it.
    let (from, to) = (place(&lab, 1.02)?, place(&lab, 1.9)?);
    drag_to(&mut lab, from, to)?;
    assert_eq!(meters(&lab), of([(0, "4/4"), (2 * BAR, "3/4")]));
    undo(&mut lab)?;
    assert_eq!(meters(&lab), waltz);

    // The first one stays.
    let (from, to) = (place(&lab, 0.02)?, place(&lab, 2.)?);
    drag_to(&mut lab, from, to)?;
    key(&mut lab, KeyCode::Delete)?;
    assert_eq!(meters(&lab), waltz);
    click(&mut lab, 1.02, PointerButton::Primary)?;
    key(&mut lab, KeyCode::Delete)?;
    assert_eq!(meters(&lab), of([(0, "4/4")]));
    undo(&mut lab)?;
    assert_eq!(meters(&lab), waltz);
    Ok(())
}

/// It began before the bars in view, and its meter stands at the left edge.
#[test]
fn a_meter_out_of_view_moves_only_past_half_a_bar() -> TestResult {
    let mut lab = waltz()?;
    let before = meters(&lab);
    lab.click("later")?;
    let edge = place(&lab, 0.02)?;
    let revision = lab.revision();
    for right in [-6., 6.] {
        drag_to(&mut lab, edge, edge.offset(right, 0.)?)?;
        assert_eq!(lab.revision(), revision, "{right}");
    }
    // To and fro.
    let far = place(&lab, 1.5)?;
    pointer(
        &mut lab.ui,
        edge,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, far, PointerKind::Move)?;
    pointer(&mut lab.ui, edge, PointerKind::Move)?;
    let release = PointerKind::Release(PointerButton::Primary);
    pointer(&mut lab.ui, edge, release)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(meters(&lab), before);
    drag_to(&mut lab, edge, far)?;
    assert!(meters(&lab)[1].0 >= 4 * BAR);
    Ok(())
}

/// Travel past the last free bar is not kept.
#[test]
fn a_drag_turns_at_the_bar_before_the_next_meter() -> TestResult {
    let mut lab = open_edited(|data| {
        let change = |at, text| -> Checked<_> {
            Ok(perty_project::transport::MeterChange {
                at: perty_project::automation::SongTick::new(at),
                meter: arrangement::meter::parse(text).map_err(app_error)?,
            })
        };
        data.transport.meter_changes = vec![change(BAR, "4/4")?, change(3 * BAR, "4/4")?];
        Ok(())
    })?;
    let from = place(&lab, 1.02)?;
    let (past, back) = (place(&lab, 3.5)?, place(&lab, 2.8)?);
    pointer(
        &mut lab.ui,
        from,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, past, PointerKind::Move)?;
    pointer(&mut lab.ui, back, PointerKind::Move)?;
    let release = PointerKind::Release(PointerButton::Primary);
    pointer(&mut lab.ui, back, release)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(meters(&lab)[1].0, BAR);
    Ok(())
}

/// Two bars of 4/4 where the second one is cut short by 3/4.
#[test]
fn a_meter_inside_a_bar_stays_until_it_is_moved() -> TestResult {
    let mut lab = open_edited(|data| {
        data.transport.meter_changes = vec![perty_project::transport::MeterChange {
            at: perty_project::automation::SongTick::new(5760),
            meter: arrangement::meter::parse("3/4").map_err(app_error)?,
        }];
        Ok(())
    })?;
    let (before, revision) = (meters(&lab), lab.revision());
    // Down, and a little to the side.
    let from = place(&lab, 1.51)?;
    for to in [(0., 30.), (12., 2.)] {
        let to = Point::new(from.x() + to.0, from.y() + to.1)?;
        drag_to(&mut lab, from, to)?;
        assert_eq!(lab.revision(), revision);
    }
    // The bar that it has can be typed.
    click(&mut lab, 1.51, PointerButton::Primary)?;
    key(&mut lab, KeyCode::F2)?;
    let bar = (lab.ui.find_descendant(&lab.root, "music-meter-bar")?).ok_or("bar")?;
    Driver::new(&mut lab.ui).click(&bar)?;
    type_over(&mut lab, "3")?;
    assert_eq!(meters(&lab), before);
    let to = place(&lab, 1.95)?;
    let from = place(&lab, 1.51)?;
    drag_to(&mut lab, from, to)?;
    assert_eq!(meters(&lab)[1].0, 2 * BAR);
    Ok(())
}

#[test]
fn a_meter_is_chosen_from_its_menu_and_placed_in_inspector() -> TestResult {
    let mut lab = waltz()?;
    click(&mut lab, 0.02, PointerButton::Secondary)?;
    assert!(!menu_open(&mut lab, "timeline-menu")?);
    assert!(!menu_open(&mut lab, "tempo-menu")?);
    assert!(menu_open(&mut lab, "meter-menu")?);
    let menu = (lab.ui.find_descendant(&lab.root, "meter-menu")?).ok_or("menu")?;
    let mut driver = Driver::new(&mut lab.ui);
    let items = driver.exposed_part(&menu, "items")?;
    driver.click_item(&items, 1)?;
    let meters_menu = driver.exposed_part(&menu, "submenu/meters")?;
    let choices = driver.exposed_part(&meters_menu, "items")?;
    driver.click_item(&choices, 0)?;
    driver.settle()?;
    // Later changes keep their time.
    assert_eq!(meters(&lab), of([(0, "2/4"), (BAR, "3/4")]));

    // It is the third bar now.
    click(&mut lab, 1.02, PointerButton::Primary)?;
    let page = (lab.ui.find_descendant(&lab.root, "meter-inspector-3840")?).ok_or("page")?;
    let bar = (lab.ui.find_descendant(&page, "music-meter-bar")?).ok_or("bar")?;
    for (typed, at) in [("2.5", BAR), ("2", BAR / 2)] {
        Driver::new(&mut lab.ui).click(&bar)?;
        type_over(&mut lab, typed)?;
        assert_eq!(meters(&lab)[1].0, at, "{typed}");
    }
    let page = lab.ui.find_descendant(&lab.root, "meter-inspector-1920")?;
    assert!(page.is_some());
    Ok(())
}

#[test]
fn sections_and_clips_follow_the_bars() -> TestResult {
    let mut lab = waltz()?;
    let strip = |lab: &Lab, at| below(lab, at, arrangement::TOP - 10.);
    // From the second bar into the third.
    let (from, to) = (strip(&lab, 1.1)?, strip(&lab, 2.)?);
    drag_to(&mut lab, from, to)?;
    let section = lab.snapshot().document().data().transport.sections[0].clone();
    assert_eq!(
        (section.start.as_u64(), section.end().as_u64()),
        (BAR, BAR + 2 * 2880)
    );

    let row = arrangement::TOP + 22. + 12.;
    let starts = |lab: &Lab| -> Vec<u64> {
        let snapshot = lab.snapshot();
        let placements = &snapshot.document().data().placements;
        (placements.iter())
            .filter_map(|placement| match placement {
                perty_project::timeline::Placement::Pattern(clip) => Some(clip.start.as_u64()),
                _ => None,
            })
            .collect()
    };
    // The third bar begins at 1.75.
    let clip = below(&lab, 1.9, row)?;
    click_at(&mut lab, clip, PointerButton::Primary)?;
    assert_eq!(starts(&lab), [BAR + 2880]);
    let to = below(&lab, 2.6, row)?;
    drag_to(&mut lab, clip, to)?;
    assert_eq!(starts(&lab), [BAR + 2 * 2880]);

    // Its pattern is one bar of 4/4, so the edge lies inside the next bar. A click there
    // changes nothing, and a drag takes it to the end of the bar.
    let length = |lab: &Lab| match &lab.snapshot().document().data().placements[0] {
        perty_project::timeline::Placement::Pattern(clip) => {
            clip.length_override.map(|length| length.as_u64())
        }
        _ => None,
    };
    let edge = below(&lab, 3.495, row)?;
    let to = below(&lab, 3.6, row)?;
    drag_to(&mut lab, edge, to)?;
    assert_eq!(length(&lab), Some(2 * 2880));
    undo(&mut lab)?;
    click_at(&mut lab, edge, PointerButton::Primary)?;
    assert_eq!(length(&lab), None);
    // Not a second click on the edge, which opens the pattern.
    click(&mut lab, 0.02, PointerButton::Primary)?;
    // To one bar of 3/4.
    let to = below(&lab, 3., row)?;
    drag_to(&mut lab, edge, to)?;
    assert_eq!(length(&lab), Some(2880));

    // The first clip of a song in 3/4 is cut to its bar too.
    let mut lab = open_edited(|data| {
        data.transport.default_meter = arrangement::meter::parse("3/4").map_err(app_error)?;
        Ok(())
    })?;
    let clip = below(&lab, 0.1, arrangement::TOP + 12.)?;
    click_at(&mut lab, clip, PointerButton::Primary)?;
    let edge = below(&lab, 0.995, arrangement::TOP + 12.)?;
    let to = below(&lab, 0.5, arrangement::TOP + 12.)?;
    drag_to(&mut lab, edge, to)?;
    assert_eq!(length(&lab), Some(2880));
    Ok(())
}
