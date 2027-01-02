//! Changing the tempo of the song in the row above the tracks.
use super::{
    sections::{BAR, Checked, arranged, below, click_at, drag_to, key, menu_open, open},
    *,
};
use crate::app::arrangement;
use perty_project::{
    automation::SongTick,
    transport::{TempoBpm, TempoChange, TempoShape},
};

/// A place in the row. Four bars are in view.
fn place(lab: &Lab, bar: f32) -> Checked<Point> {
    below(lab, bar, arrangement::TOP + 30.)
}

fn click(lab: &mut Lab, bar: f32, button: PointerButton) -> TestResult {
    let at = place(lab, bar)?;
    click_at(lab, at, button)
}

/// Bars from the start of the song, beats per minute, and whether it ramps to the next.
fn tempos(lab: &Lab) -> Vec<(f64, f64, bool)> {
    let snapshot = lab.snapshot();
    let points = snapshot.document().data().transport.tempo_points();
    (points.iter())
        .map(|point| {
            let ramp = point.shape == TempoShape::LinearPeriod;
            let bar = point.at.as_u64() as f64 / BAR as f64;
            (bar, point.bpm.as_f64(), ramp)
        })
        .collect()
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

#[test]
fn points_are_added_tuned_moved_and_removed() -> TestResult {
    let mut lab = arranged()?;
    let [(_, start, _)] = tempos(&lab)[..] else {
        return Err("one tempo".into());
    };
    // The row is hidden at first. Showing it edits nothing.
    let revision = lab.revision();
    lab.click("tempo-row")?;
    assert_eq!(lab.revision(), revision);

    // A new point changes nothing that is heard, and lies on a beat.
    click(&mut lab, 2.05, PointerButton::Primary)?;
    assert_eq!(tempos(&lab), [(0., start, false), (2., start, false)]);
    let (from, up) = (place(&lab, 2.)?, |at: Point, by| {
        Point::new(at.x() + 3., at.y() - by)
    });
    // A drag up also goes sideways a little, which does not move the point.
    drag_to(&mut lab, from, up(from, 20.)?)?;
    assert_eq!(tempos(&lab)[1], (2., start + 20., false));
    let to = place(&lab, 1.25)?;
    drag_to(&mut lab, from, to)?;
    assert_eq!(tempos(&lab)[1], (1.25, start + 20., false));

    // A new one can be drawn in one go.
    let from = place(&lab, 3.)?;
    drag_to(&mut lab, from, up(from, -30.)?)?;
    let all = [
        (0., start, false),
        (1.25, start + 20., false),
        (3., start - 10., false),
    ];
    assert_eq!(tempos(&lab), all);
    key(&mut lab, KeyCode::Delete)?;
    assert_eq!(tempos(&lab), all[..2]);
    undo(&mut lab)?;
    assert_eq!(tempos(&lab), all);

    // The first one is the tempo in the toolbar, and stays at the start.
    let from = place(&lab, 0.01)?;
    let to = Point::new(from.x() + 60., from.y() - 10.)?;
    let revision = lab.revision();
    drag_to(&mut lab, from, to)?;
    assert_eq!(lab.revision(), revision);
    drag_to(&mut lab, from, up(from, 10.)?)?;
    assert_eq!(tempos(&lab)[0], (0., start + 10., false));
    assert_eq!(lab.session.tempo.get()?, start + 10.);
    let revision = lab.revision();
    key(&mut lab, KeyCode::Delete)?;
    assert_eq!(lab.revision(), revision);
    for _ in 0..5 {
        undo(&mut lab)?;
    }
    assert_eq!(tempos(&lab), [(0., start, false)]);
    Ok(())
}

#[test]
fn a_point_is_changed_from_its_menu_and_in_inspector() -> TestResult {
    let song = arrangement::lab().map_err(app_error)?;
    let mut data = song.core.snapshot().document().candidate();
    let change = |bars, bpm: f64, shape| -> Checked<_> {
        Ok(TempoChange {
            at: SongTick::new(bars * BAR),
            bpm: TempoBpm::try_from(bpm)?,
            shape,
        })
    };
    data.transport.tempo_changes = vec![
        change(0, 120., TempoShape::Step)?,
        change(1, 120., TempoShape::Step)?,
        change(3, 60., TempoShape::Step)?,
    ];
    // A song that changes tempo shows the row at once.
    let mut lab = open(crate::song::Song::of(data).map_err(app_error)?)?;
    click(&mut lab, 1., PointerButton::Secondary)?;
    assert!(!menu_open(&mut lab, "timeline-menu")?);
    assert!(menu_open(&mut lab, "tempo-menu")?);
    let menu = (lab.ui.find_descendant(&lab.root, "tempo-menu")?).ok_or("menu")?;
    let mut driver = Driver::new(&mut lab.ui);
    let items = driver.exposed_part(&menu, "items")?;
    driver.click_item(&items, 1)?;
    let shapes = driver.exposed_part(&menu, "submenu/tempo-shape")?;
    let choices = driver.exposed_part(&shapes, "items")?;
    driver.click_item(&choices, 1)?;
    driver.settle()?;
    assert_eq!(tempos(&lab)[1], (1., 120., true));

    // A point on the ramp has the tempo that is heard there, and goes on with it.
    click(&mut lab, 2., PointerButton::Primary)?;
    assert_eq!(tempos(&lab)[2], (2., 80., true));
    key(&mut lab, KeyCode::F2)?;
    type_over(&mut lab, "92.5")?;
    assert_eq!(tempos(&lab)[2], (2., 92.5, true));
    let page = (lab.ui.find_descendant(&lab.root, "tempo-inspector-7680")?).ok_or("page")?;
    let bar = (lab.ui.find_descendant(&page, "music-tempo-bar")?).ok_or("bar")?;
    Driver::new(&mut lab.ui).click(&bar)?;
    type_over(&mut lab, "3.5")?;
    assert_eq!(tempos(&lab)[2], (2.5, 92.5, true));
    // Inspector follows it there.
    let page = lab.ui.find_descendant(&lab.root, "tempo-inspector-9600")?;
    assert!(page.is_some());

    // So it does when it is pinned. A drag back to where it began changes nothing.
    let panels = (lab.ui.find_descendant(&lab.root, "arrangement-panels")?).ok_or("panels")?;
    let mode = (lab.ui.find_descendant(&panels, "inspector-mode")?).ok_or("mode")?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&mode, "trigger")?;
    let items = driver.exposed_part(&mode, "items")?;
    driver.click(&trigger)?;
    driver.click_item(&items, 2)?;
    driver.settle()?;
    let (from, to) = (place(&lab, 2.5)?, place(&lab, 1.5)?);
    drag_to(&mut lab, from, to)?;
    assert_eq!(tempos(&lab)[2], (1.5, 92.5, true));
    let page = lab.ui.find_descendant(&lab.root, "tempo-inspector-5760")?;
    assert!(page.is_some());
    let revision = lab.revision();
    pointer(&mut lab.ui, to, PointerKind::Press(PointerButton::Primary))?;
    let above = Point::new(to.x(), to.y() - 20.)?;
    pointer(&mut lab.ui, above, PointerKind::Move)?;
    pointer(&mut lab.ui, to, PointerKind::Move)?;
    let release = PointerKind::Release(PointerButton::Primary);
    pointer(&mut lab.ui, to, release)?;
    assert_eq!(lab.revision(), revision);
    Ok(())
}

#[test]
fn tempo_reverses_immediately_below_the_floor() -> TestResult {
    let mut lab = arranged()?;
    lab.click("tempo-row")?;
    let start = place(&lab, 0.01)?;
    let beyond = start.offset(0., 300.)?;
    pointer(
        &mut lab.ui,
        start,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, beyond, PointerKind::Move)?;
    lab.ui.native_modifiers(pert_ui::Modifiers {
        shift: true,
        ..Default::default()
    })?;
    pointer(
        &mut lab.ui,
        beyond.offset(0., -5.)?,
        PointerKind::Release(PointerButton::Primary),
    )?;
    lab.ui.native_modifiers(pert_ui::Modifiers::default())?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(tempos(&lab)[0].1, 20.5);
    Ok(())
}
