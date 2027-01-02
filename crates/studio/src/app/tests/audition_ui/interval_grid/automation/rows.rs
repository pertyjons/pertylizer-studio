//! The same lanes as columns in the Tracker.
use super::*;
use perty_project::{
    authoring::operations::{AutomationEdit, AutomationLaneDraft, ProjectOperation as Op},
    timeline::{ClipLane, MixParameter, RelativeTarget},
};

const EDITORS: [(Workspace, &str); 2] = [
    (Workspace::Patterns, "note-editor"),
    (Workspace::Arrangement, "embedded-roll"),
];

fn keys(lab: &mut Lab, codes: &[KeyCode]) -> TestResult {
    let mut driver = Driver::new(&mut lab.ui);
    for code in codes {
        driver.key(*code)?;
        driver.settle()?;
    }
    Ok(())
}

fn primary(lab: &mut Lab, key: char, code: KeyCode) -> TestResult {
    let mut driver = Driver::new(&mut lab.ui);
    driver.chord(pert_ui::KeyChord::primary(key), code)?;
    driver.settle()?;
    Ok(())
}

fn lane(lab: &Lab) -> ClipLane {
    lab.snapshot().document().data().patterns[0].automation[0].clone()
}

fn read(lab: &Lab) -> Vec<(u64, f32)> {
    let points = lane(lab).points.into_iter();
    points
        .map(|point| (point.at.as_u64(), point.value.as_normalized().as_f32()))
        .collect()
}

/// One entry of what the Tracker says about itself.
fn told(lab: &Lab, editor: &WidgetId, name: &str) -> Result<Value, Failure> {
    let details = crate::app::tests::ui_pilot::inspect(&lab.ui, editor)?.details;
    let Some(Value::Object(tracker)) = details.properties.get("tracker") else {
        return Err("tracker".into());
    };
    Ok(tracker.get(name).ok_or("entry")?.clone())
}

/// A pattern with a lane for Pan, in the Tracker of `editor`, with the cursor in the lane.
fn in_lane((view, key): (Workspace, &str)) -> Result<(Lab, WidgetId), Failure> {
    let mut song = arrangement::lab().map_err(app_error)?;
    let pattern = song.core.snapshot().document().data().patterns[0].id;
    let draft = AutomationLaneDraft::Pattern {
        pattern,
        target: RelativeTarget::ThisTrackPerformanceMix(MixParameter::Pan),
        points: Vec::new(),
    };
    song.apply(Op::Automation(AutomationEdit::Create(draft)))
        .map_err(app_error)?;
    let mut lab = Lab::mount(song)?;
    open(&mut lab, view, key)?;
    lab.edit_as(key, "Tracker")?;
    let node = lab.ui.find_descendant(&lab.root, key)?.ok_or("tracker")?;
    lab.ui.focus(&node)?;
    keys(&mut lab, &[KeyCode::Home, KeyCode::ArrowLeft])?;
    Ok((lab, node))
}

#[test]
fn values_are_typed_stepped_and_removed_in_rows() -> TestResult {
    for editor in EDITORS {
        use KeyCode::*;
        let (mut lab, node) = in_lane(editor)?;
        let start = lab.snapshot();
        let notes = start.document().data().patterns[0].notes.clone();
        // The first minus is a sign, and nothing is written before Enter.
        keys(&mut lab, &[Minus, Digit5, Digit0])?;
        assert_eq!(told(&lab, &node, "typed")?, Value::Text("-50".into()));
        assert_eq!(lab.revision(), start.revision());
        keys(&mut lab, &[Enter, ArrowDown, ArrowDown])?;
        keys(&mut lab, &[Digit5, Digit2, Period, Digit0, Enter])?;
        let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
            return Err("row length".into());
        };
        let step = step as u64;
        assert_eq!(read(&lab), [(0, 0.25), (2 * step, 0.76)]);
        assert_eq!(told(&lab, &node, "typed")?, Value::Text(String::new()));
        let Value::List(columns) = told(&lab, &node, "lanes")? else {
            return Err("lanes".into());
        };
        let Some(Value::Object(column)) = columns.first() else {
            return Err("lane".into());
        };
        assert_eq!(column["name"], Value::Text("Track → Pan".into()));
        let Value::List(cells) = &column["cells"] else {
            return Err("cells".into());
        };
        let Value::Object(between) = &cells[1] else {
            return Err("cell".into());
        };
        assert_eq!(between["between"], Value::Text("1".into()));

        // Letters do not reach the keyboard, and a wrong value stays to be corrected.
        let typed = lab.revision();
        keys(&mut lab, &[KeyZ, KeyA, Digit1, Digit0, Digit1, Enter])?;
        assert_eq!(told(&lab, &node, "typed")?, Value::Text("101".into()));
        assert_eq!(lab.revision(), typed);
        keys(&mut lab, &[Escape, Equal])?;
        assert!((read(&lab)[1].1 - 0.77).abs() < 1e-5);

        // Two rows go on below, and Delete empties a selection.
        keys(&mut lab, &[Home])?;
        for _ in 0..2 {
            let chord = pert_ui::KeyChord::named(ArrowDown).shifted();
            Driver::new(&mut lab.ui).chord(chord, ArrowDown)?;
        }
        primary(&mut lab, 'c', KeyC)?;
        keys(&mut lab, &[ArrowDown])?;
        primary(&mut lab, 'v', KeyV)?;
        let times: Vec<_> = read(&lab).iter().map(|point| point.0).collect();
        assert_eq!(times, [0, 2 * step, 3 * step, 5 * step]);
        keys(&mut lab, &[Home])?;
        let chord = pert_ui::KeyChord::named(End).shifted();
        Driver::new(&mut lab.ui).chord(chord, End)?;
        keys(&mut lab, &[Delete])?;
        assert!(read(&lab).is_empty());
        let after = lab.snapshot().document().data().patterns[0].notes.clone();
        assert_eq!(after, notes);
        for _ in 0..5 {
            lab.history(pert_ui::KeyChord::primary('z'))?;
        }
        assert_eq!(lab.snapshot().document(), start.document());
    }
    Ok(())
}

/// Pan has a sign, but minus also goes down, one step for each key.
#[test]
fn minus_goes_on_down_once_a_point_moves() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = in_lane(EDITORS[0])?;
    keys(&mut lab, &[Digit5, Digit0, Enter, Minus])?;
    assert_eq!(told(&lab, &node, "typed")?, Value::Text("-".into()));
    keys(&mut lab, &[Minus, Minus, Minus])?;
    assert!((read(&lab)[0].1 - 0.72).abs() < 1e-5, "{:?}", read(&lab));
    keys(&mut lab, &[Equal, Minus])?;
    assert!((read(&lab)[0].1 - 0.72).abs() < 1e-5);
    keys(&mut lab, &[Escape, Minus, Digit5, Enter])?;
    assert_eq!(read(&lab), [(0, 0.475)]);
    // Without a point there is nothing to move, so minus is a sign again.
    keys(&mut lab, &[Delete, Equal, Minus])?;
    assert_eq!(told(&lab, &node, "typed")?, Value::Text("-".into()));
    Ok(())
}

/// A range that began in a bar that is gone cannot write past the end, and the line about
/// the lane goes with the Tracker.
#[test]
fn a_shorter_pattern_and_the_piano_roll_let_go_of_the_lane() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = in_lane(EDITORS[0])?;
    lab.click("note-editor-extend")?;
    lab.ui.focus(&node)?;
    keys(&mut lab, &[End])?;
    let chord = pert_ui::KeyChord::named(Home).shifted();
    Driver::new(&mut lab.ui).chord(chord, Home)?;
    lab.click("note-editor-shorten")?;
    lab.ui.focus(&node)?;
    keys(&mut lab, &[Digit5, Enter])?;
    assert_eq!(read(&lab), [(0, 0.525)]);
    lab.edit_as("note-editor", "Piano Roll")?;
    let line = status_of(&mut lab, NOTES, "roll-help")?;
    assert!(!line.contains("Track → Pan"), "{line}");
    Ok(())
}

/// The cursor stays in the voices when its lane comes back.
#[test]
fn a_lane_that_goes_does_not_take_the_cursor_back() -> TestResult {
    let (mut lab, node) = in_lane(EDITORS[0])?;
    let field = |lab: &Lab| -> Result<Value, Failure> {
        let Value::Object(cursor) = told(lab, &node, "cursor")? else {
            return Err("cursor".into());
        };
        Ok(cursor["field"].clone())
    };
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(told(&lab, &node, "lanes")?, Value::List(Vec::new()));
    assert_eq!(field(&lab)?, Value::Text("note".into()));
    let line = status_of(&mut lab, NOTES, "roll-help")?;
    assert!(!line.contains("Track → Pan"), "{line}");
    lab.history(pert_ui::KeyChord::primary('y'))?;
    assert_eq!(lane(&lab).points, []);
    assert_eq!(field(&lab)?, Value::Text("note".into()));
    Ok(())
}

/// The curve is in Patterns, wherever the Tracker is.
#[test]
fn enter_opens_the_lane_as_a_curve() -> TestResult {
    for editor in EDITORS {
        let (mut lab, _) = in_lane(editor)?;
        let panels = lab.session.pattern_panels.clone();
        let open = panels.expanded_binding(&lab.ui, crate::app::curves::KEY)?;
        assert!(!open.get()?);
        // The editor can be gone when the key comes up.
        lab.ui.key_input(KeyCode::Enter, KeyAction::Press)?;
        Driver::new(&mut lab.ui).settle()?;
        lab.ui.key_input(KeyCode::Enter, KeyAction::Release)?;
        let curve = part(&lab, NOTES, "automation-curve")?;
        assert!(open.get()? && lab.ui.bounds(&curve)?.is_some());
        let id = lane(&lab).id;
        assert_eq!(lab.session.pattern_lane.get()?, Some(id));
        let view = lab.session.nav.objects.current(Workspace::Patterns)?;
        assert!(matches!(view, Some(Object::Pattern(_))));
    }
    Ok(())
}

#[test]
fn hiding_automation_keeps_notes_and_survives_compact() -> TestResult {
    for editor in EDITORS {
        let (mut lab, node) = in_lane(editor)?;
        let revision = lab.revision();
        let toggle = format!("{}-automation", editor.1);
        let hidden = Value::List(Vec::new());
        assert_ne!(told(&lab, &node, "lanes")?, hidden);
        lab.click(&toggle)?;
        assert_eq!(told(&lab, &node, "lanes")?, hidden);
        let Value::Object(cursor) = told(&lab, &node, "cursor")? else {
            return Err("cursor".into());
        };
        assert_eq!(cursor["field"], Value::Text("note".into()));
        lab.click("compact")?;
        lab.click("compact")?;
        assert_eq!(told(&lab, &node, "lanes")?, hidden);
        lab.click(&toggle)?;
        assert_ne!(told(&lab, &node, "lanes")?, hidden);
        assert_eq!(lab.revision(), revision);
    }
    Ok(())
}

#[test]
fn leaving_compact_keeps_the_active_voice_visible_without_automation() -> TestResult {
    for editor in EDITORS {
        let (mut lab, node) = in_lane(editor)?;
        lab.click(&format!("{}-automation", editor.1))?;
        lab.click("compact")?;
        lab.ui.focus(&node)?;
        keys(&mut lab, &[KeyCode::ArrowRight; 7])?;
        lab.click("compact")?;
        let Value::List(voices) = told(&lab, &node, "voices")? else {
            return Err("voices".into());
        };
        assert!(
            voices.iter().any(
                |v| matches!(v, Value::Object(fields) if fields["voice"] == Value::Number(8.))
            )
        );
    }
    Ok(())
}

/// The cursor goes between lanes and voices, and Compact leaves only the voices.
#[test]
fn lanes_and_voices_share_the_row() -> TestResult {
    use KeyCode::*;
    let (mut lab, node) = in_lane(EDITORS[0])?;
    let cursor = |lab: &Lab, name: &str| -> Result<Value, Failure> {
        let Value::Object(cursor) = told(lab, &node, "cursor")? else {
            return Err("cursor".into());
        };
        Ok(cursor[name].clone())
    };
    let field = |name: &str| Value::Text(name.to_owned());
    assert_eq!(cursor(&lab, "field")?, field("automation"));
    let line = status_of(&mut lab, NOTES, "roll-help")?;
    assert!(line.starts_with("Track → Pan · Type -100 to 100"), "{line}");
    keys(&mut lab, &[ArrowRight])?;
    assert_eq!(cursor(&lab, "field")?, field("note"));
    keys(&mut lab, &[ArrowLeft, Tab])?;
    assert_eq!(cursor(&lab, "field")?, field("note"));

    // A click on a cell goes there too.
    let r = lab.ui.bounds(&node)?.ok_or("bounds")?;
    let cell = Point::new(r.x() + 100., r.y() + 23. * 3.5)?;
    Driver::new(&mut lab.ui).click_at(cell)?;
    assert_eq!(cursor(&lab, "field")?, field("automation"));
    assert_eq!(cursor(&lab, "row")?, Value::Number(2.));
    lab.click("compact")?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(cursor(&lab, "field")?, field("note"));
    assert_eq!(told(&lab, &node, "lanes")?, Value::List(Vec::new()));
    Ok(())
}

#[test]
fn tracker_curve_click_drag_bend_and_cancel() -> TestResult {
    for editor in EDITORS {
        let (mut lab, node) = in_lane(editor)?;
        let r = lab.ui.bounds(&node)?.ok_or("tracker bounds")?;
        let Value::Number(step) = told(&lab, &node, "ticks_per_row")? else {
            return Err("row length".into());
        };
        let step = step as u64;
        let place = |row: f32, level: f32| {
            Point::new(r.x() + 168. + 92. * level, r.y() + 23. * (row + 1.5))
        };
        let first = place(0., 0.25)?;
        let last = place(2., 0.75)?;
        let before = lab.revision();
        for at in [first, last] {
            let mut driver = Driver::new(&mut lab.ui);
            driver.click_at(at)?;
            driver.settle()?;
            if at == first {
                assert_eq!(before, lab.revision());
            }
            let mut driver = Driver::new(&mut lab.ui);
            driver.click_at(at)?;
            driver.settle()?;
        }
        assert_eq!(read(&lab), [(0, 0.25), (2 * step, 0.75)]);
        lab.ui.native_modifiers(pert_ui::Modifiers {
            shift: true,
            ..Default::default()
        })?;
        Driver::new(&mut lab.ui).drag(first, place(0., 0.75)?)?;
        lab.ui.native_modifiers(pert_ui::Modifiers::default())?;
        Driver::new(&mut lab.ui).settle()?;
        assert!((read(&lab)[0].1 - 0.30).abs() < 0.001);
        lab.history(pert_ui::KeyChord::primary('z'))?;
        let start = lab.revision();
        let moved = place(1., 0.5)?;
        pointer(
            &mut lab.ui,
            first,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut lab.ui, moved, PointerKind::Move)?;
        assert_eq!(lab.revision(), start);
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
        pointer(
            &mut lab.ui,
            moved,
            PointerKind::Release(PointerButton::Primary),
        )?;
        assert_eq!(lab.revision(), start);
        Driver::new(&mut lab.ui).drag(first, moved)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(read(&lab), [(step, 0.5), (2 * step, 0.75)]);
        lab.history(pert_ui::KeyChord::primary('z'))?;
        assert_eq!(read(&lab), [(0, 0.25), (2 * step, 0.75)]);
        Driver::new(&mut lab.ui).drag(place(1., 0.5)?, place(1., 0.75)?)?;
        Driver::new(&mut lab.ui).settle()?;
        assert!(matches!(
            lane(&lab).points[0].curve,
            AutomationCurve::Exponential(_)
        ));
        let bent = lab.snapshot();
        lab.history(pert_ui::KeyChord::primary('z'))?;
        assert_eq!(lane(&lab).points[0].curve, AutomationCurve::Linear);
        lab.history(pert_ui::KeyChord::primary('y'))?;
        assert_eq!(bent.document(), lab.snapshot().document());
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("curve.ptz.zip");
        assert!(matches!(
            lab.session
                .owner
                .borrow()
                .save_native(&path)
                .map_err(app_error)?,
            crate::song::SaveOutcome::Durable
        ));
        let reopened = Song::open_native(&path).map_err(app_error)?;
        assert_eq!(bent.document(), reopened.core.snapshot().document());
        for kind in [PointerKind::Press, PointerKind::Release] {
            pointer(&mut lab.ui, last, kind(PointerButton::Secondary))?;
        }
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(read(&lab), [(0, 0.25)]);
    }
    Ok(())
}

#[test]
fn shift_changes_only_new_motion_during_a_tracker_curve_drag() -> TestResult {
    use KeyCode::{Digit0, Digit5, Enter, Minus};
    use PointerButton::Primary;
    use PointerKind::{Move, Press, Release};

    for editor in EDITORS {
        let (mut lab, node) = in_lane(editor)?;
        keys(&mut lab, &[Minus, Digit5, Digit0, Enter])?;
        let r = lab.ui.bounds(&node)?.ok_or("tracker bounds")?;
        let start = Point::new(r.x() + 191., r.y() + 34.5)?;
        let middle = start.offset(23., 0.)?;
        let right = start.offset(46., 0.)?;
        let before = lab.revision();
        pointer(&mut lab.ui, start, Press(Primary))?;
        pointer(&mut lab.ui, middle, Move)?;
        lab.ui.native_modifiers(pert_ui::Modifiers {
            shift: true,
            ..Default::default()
        })?;
        pointer(&mut lab.ui, right, Move)?;
        lab.ui.native_modifiers(pert_ui::Modifiers::default())?;
        pointer(&mut lab.ui, right, Move)?;
        assert_eq!(before, lab.revision());
        // +25%, +2.5% and -50% leave a nonzero change even back at the press.
        pointer(&mut lab.ui, start, Release(Primary))?;
        Driver::new(&mut lab.ui).settle()?;
        assert!((read(&lab)[0].1 - 0.025).abs() < 0.00001);
        lab.history(pert_ui::KeyChord::primary('z'))?;
        assert_eq!(read(&lab), [(0, 0.25)]);
    }
    Ok(())
}

#[test]
fn tracker_reverses_from_the_value_limit_outside_the_column() -> TestResult {
    let (mut lab, node) = in_lane(EDITORS[0])?;
    keys(&mut lab, &[KeyCode::Digit0, KeyCode::Enter])?;
    let r = lab.ui.bounds(&node)?.ok_or("bounds")?;
    let start = Point::new(r.x() + 214., r.y() + 34.5)?;
    let beyond = start.offset(138., 0.)?;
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
        beyond.offset(-46., 0.)?,
        PointerKind::Release(PointerButton::Primary),
    )?;
    lab.ui.native_modifiers(pert_ui::Modifiers::default())?;
    Driver::new(&mut lab.ui).settle()?;
    assert!((read(&lab)[0].1 - 0.95).abs() < 0.00001);
    Ok(())
}

#[test]
fn horizontal_scrollbar_returns_to_the_curve_without_moving_the_cursor() -> TestResult {
    for editor in EDITORS {
        let (mut lab, node) = in_lane(editor)?;
        let revision = lab.revision();
        // Cross the lane and enough note fields to scroll it off the left edge.
        keys(&mut lab, &[KeyCode::ArrowRight; 21])?;
        let cursor = told(&lab, &node, "cursor")?;
        let r = lab.ui.bounds(&node)?.ok_or("tracker")?;
        let y = r.y() + r.height() - 4.;
        let left = Point::new(r.x() + 85., y)?;
        let right = Point::new(r.x() + r.width() - 30., y)?;
        let hidden = Value::List(Vec::new());
        assert_eq!(told(&lab, &node, "lanes")?, hidden);
        Driver::new(&mut lab.ui).drag(right, left)?;
        assert_ne!(told(&lab, &node, "lanes")?, hidden);
        Driver::new(&mut lab.ui).drag(left, right)?;
        assert_eq!(told(&lab, &node, "lanes")?, hidden);
        assert_eq!(told(&lab, &node, "cursor")?, cursor);
        assert_eq!(lab.revision(), revision);
    }
    Ok(())
}
