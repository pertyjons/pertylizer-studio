use super::*;
use pert_ui::KeyChord;

fn lower(lab: &mut Lab, layout: &str, offset: f32) -> TestResult {
    // The lower end of the edge can lie below the window.
    let panels = lab.ui.find_descendant(&lab.root, layout)?.ok_or("panels")?;
    let bottom = lab.ui.find_descendant(&panels, "stripe-bottom")?;
    lab.ui.reveal(&bottom.ok_or("bottom")?)?;
    Driver::new(&mut lab.ui).settle()?;
    let edge = panel_bounds(lab, layout, "stripe-right")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click_at(Point::new(
        edge.x() + 12.,
        edge.y() + edge.height() - offset,
    )?)?;
    driver.settle()?;
    Ok(())
}

#[test]
fn note_list_edits_the_selected_note_and_shares_selection() -> TestResult {
    for (view, layout, key) in [
        (Workspace::Patterns, "patterns-panels", "note-editor"),
        (
            Workspace::Arrangement,
            "arrangement-panels",
            "embedded-roll",
        ),
    ] {
        let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
        open(&mut lab, view, key)?;
        stripe(&mut lab, layout, "stripe-right")?;
        lower(&mut lab, layout, 12.)?;
        let panels = lab.ui.find_descendant(&lab.root, layout)?.ok_or("panels")?;
        let table = lab
            .ui
            .find_descendant(&panels, "note-table")?
            .ok_or("table")?;
        let before = lab.snapshot();
        let p = &before.document().data().patterns[0];
        let row = format!("p{}-n{}", p.id.as_u64(), p.notes[1].id.as_u64());
        let target = lab.ui.find_descendant(&table, &row)?.ok_or("row")?;
        let cell = lab.ui.find_descendant(&target, "pitch")?.ok_or("pitch")?;
        lab.ui.reveal(&cell)?;
        Driver::new(&mut lab.ui).settle()?;
        let point = lab.ui.bounds(&cell)?.ok_or("bounds")?.center();
        let mut driver = Driver::new(&mut lab.ui);
        driver.click_at(point)?;
        driver.settle()?;
        assert!(
            lab.ui
                .find_descendant(&panels, "music-note-name")?
                .is_some()
        );
        let mut driver = Driver::new(&mut lab.ui);
        driver.key(KeyCode::F2)?;
        driver.settle()?;
        driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
        driver.type_text("128")?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert_eq!(lab.revision(), before.revision());
        let mut driver = Driver::new(&mut lab.ui);
        driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
        driver.type_text("F4")?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert_eq!(
            lab.snapshot().document().data().patterns[0].notes[1]
                .pitch
                .as_u8(),
            65
        );
        let roll = lab.ui.find_descendant(&panels, key)?.ok_or("piano roll")?;
        lab.ui.focus(&roll)?;
        lab.history(KeyChord::primary('z'))?;
        assert_eq!(lab.snapshot().document(), before.document());
        Driver::new(&mut lab.ui).key(KeyCode::ArrowUp)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(
            lab.snapshot().document().data().patterns[0].notes[1]
                .pitch
                .as_u8(),
            65
        );
    }
    Ok(())
}

#[test]
fn reference_tools_navigate_without_editing_the_song() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Arrangement, "timeline")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click_at(Point::new(
        r.x() + arrangement::LEFT + 12.,
        r.y() + arrangement::TOP + 12.,
    )?)?;
    driver.settle()?;
    let Some(Object::Placement(pid)) = lab.session.nav.objects.current(Workspace::Arrangement)?
    else {
        return Err("placement".into());
    };
    lab.session.nav.objects.clear_placement()?;
    let before = lab.revision();
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let layout = "patterns-panels";
    lower(&mut lab, layout, 48.)?;
    let parent = lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?;
    let source = lab
        .ui
        .find_descendant(&parent, "ghost-source")?
        .ok_or("source")?;
    let toggle = lab
        .ui
        .find_descendant(&parent, "show-ghosts")?
        .ok_or("toggle")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&toggle)?;
    let control = driver.exposed_part(&source, "control")?;
    let options = driver.exposed_part(&source, "options")?;
    driver.click(&control)?;
    driver.click_item(&options, 1)?;
    driver.settle()?;
    lower(&mut lab, layout, 84.)?;
    let clip = lab
        .ui
        .find_descendant(&parent, &format!("occurrence-{}", pid.as_u64()))?
        .ok_or("occurrence")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&clip)?;
    driver.settle()?;
    assert_eq!(
        lab.session.nav.objects.current(Workspace::Arrangement)?,
        Some(Object::Placement(pid))
    );
    let timeline = lab
        .ui
        .find_descendant(&lab.root, "timeline")?
        .ok_or("timeline")?;
    assert!(ui_pilot::inspect(&lab.ui, &timeline)?.visible);
    assert_eq!(before, lab.revision());
    Ok(())
}

#[test]
fn dock_note_list_and_step_cells_with_the_wheel() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let layout = "patterns-panels";
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lower(&mut lab, layout, 12.)?;
    let right = panel_bounds(&lab, layout, "stripe-right")?;
    let rect = panel_bounds(&lab, layout, "note-table")?;
    let frame = lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?;
    let bounds = lab.ui.bounds(&frame)?.ok_or("frame")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.drag(
        Point::new(right.x() + 12., right.y() + right.height() - 12.)?,
        Point::new(bounds.center().x(), bounds.y() + bounds.height() - 5.)?,
    )?;
    driver.settle()?;
    let bottom = panel_bounds(&lab, layout, "note-table")?;
    assert!(bottom.width() > rect.width(), "{bottom:?} {rect:?}");
    assert!(bottom.y() > panel_bounds(&lab, layout, "note-editor")?.y());
    let table = lab
        .ui
        .find_descendant(&frame, "note-table")?
        .ok_or("table")?;
    let before = lab.snapshot();
    let pattern = &before.document().data().patterns[0];
    let row = format!("p{}-n{}", pattern.id.as_u64(), pattern.notes[0].id.as_u64());
    for (column, delta) in [
        ("pitch", -32.),
        ("position", -32.),
        ("length", -32.),
        ("tick", -32.),
        ("velocity", 32.),
    ] {
        let target = lab.ui.find_descendant(&table, &row)?.ok_or("note")?;
        let cell = lab.ui.find_descendant(&target, column)?.ok_or("column")?;
        let point = lab.ui.bounds(&cell)?.ok_or("cell")?.center();
        let mut driver = Driver::new(&mut lab.ui);
        driver.click_at(point)?;
        driver.key(KeyCode::F2)?;
        driver.settle()?;
        let revision = lab.revision();
        pointer(
            &mut lab.ui,
            point,
            PointerKind::Scroll(Point::new(0., delta)?),
        )?;
        assert_eq!(lab.revision(), revision);
        let mut driver = Driver::new(&mut lab.ui);
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert_ne!(lab.revision(), revision, "{column}");
    }
    let snapshot = lab.snapshot();
    let note = &snapshot.document().data().patterns[0].notes[0];
    assert_eq!(note.pitch.as_u8(), 61);
    assert_eq!(note.start.as_u64(), 241);
    assert_eq!(note.duration.ok_or("length")?.as_u64(), 720);
    assert_eq!(
        (note.velocity.as_unit().as_normalized().as_f32() * 127.).round(),
        126.
    );
    let target = lab.ui.find_descendant(&table, &row)?.ok_or("note")?;
    let cell = lab.ui.find_descendant(&target, "pitch")?.ok_or("pitch")?;
    let point = lab.ui.bounds(&cell)?.ok_or("pitch bounds")?.center();
    let mut driver = Driver::new(&mut lab.ui);
    driver.click_at(point)?;
    driver.key(KeyCode::F2)?;
    driver.settle()?;
    pointer(
        &mut lab.ui,
        point,
        PointerKind::Scroll(Point::new(0., -32.)?),
    )?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(lab.revision(), snapshot.revision());
    Ok(())
}

#[test]
fn sorted_table_tracks_a_note_selected_in_the_roll() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let layout = "patterns-panels";
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lower(&mut lab, layout, 12.)?;
    let table = panel_bounds(&lab, layout, "note-table")?;
    let header = Point::new(table.x() + 140., table.y() + 12.)?;
    let mut driver = Driver::new(&mut lab.ui);
    for _ in 0..2 {
        driver.click_at(header)?;
        driver.settle()?;
    }
    let roll = panel_bounds(&lab, layout, "note-editor")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click_at(Point::new(
        roll.x() + roll::LEFT + (roll.width() - roll::LEFT) * 0.5 / 16.,
        roll.y() + roll::TOP + (roll.height() - roll::TOP) * 12.5 / 13.,
    )?)?;
    driver.settle()?;
    let panels = lab.ui.find_descendant(&lab.root, layout)?.ok_or("panels")?;
    let table = lab
        .ui
        .find_descendant(&panels, "note-table")?
        .ok_or("table")?;
    let body = lab.ui.find_descendant(&table, "body")?.ok_or("body")?;
    lab.ui.focus(&body)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.key(KeyCode::F2)?;
    driver.settle()?;
    let snapshot = lab.snapshot();
    let p = &snapshot.document().data().patterns[0];
    let row = format!("p{}-n{}", p.id.as_u64(), p.notes[0].id.as_u64());
    let selected = lab
        .ui
        .find_descendant(&table, &row)?
        .ok_or("selected note")?;
    assert!(
        lab.ui
            .find_descendant(&selected, "note-cell-editor")?
            .is_some()
    );
    Ok(())
}

#[test]
fn compact_note_list_filters_without_changing_the_pattern() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    compact(&mut lab)?;
    let layout = "patterns-panels";
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let frame = lab
        .ui
        .find_descendant(&lab.root, layout)?
        .ok_or("patterns")?;
    let stripe = lab
        .ui
        .find_descendant(&frame, "stripe-right")?
        .ok_or("stripe")?;
    lab.ui.reveal(&stripe)?;
    Driver::new(&mut lab.ui).settle()?;
    lower(&mut lab, layout, 12.)?;
    let filter = lab
        .ui
        .find_descendant(&frame, "toggle-filter")?
        .ok_or("filter")?;
    lab.ui.reveal(&filter)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.settle()?;
    driver.click(&filter)?;
    driver.settle()?;
    let field = lab
        .ui
        .find_descendant(&frame, "filter-field")?
        .ok_or("field")?;
    lab.ui.reveal(&field)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.settle()?;
    driver.click(&field)?;
    driver.type_text("E4")?;
    driver.settle()?;
    let snapshot = lab.snapshot();
    let p = &snapshot.document().data().patterns[0];
    let table = lab
        .ui
        .find_descendant(&frame, "note-table")?
        .ok_or("table")?;
    for (index, note) in p.notes.iter().enumerate() {
        let key = format!("p{}-n{}", p.id.as_u64(), note.id.as_u64());
        assert_eq!(lab.ui.find_descendant(&table, &key)?.is_some(), index == 1);
    }
    assert_eq!(p.notes.len(), 4);
    Ok(())
}
