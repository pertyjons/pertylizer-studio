//! Changing the meter of the song in the row above the tracks.
use super::{
    sections::{BAR, Checked, arranged, below, click_at, drag_to, key, menu_open},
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
    Ok(())
}
