//! Exercise both presentations against the mounted document and real history.
use super::*;

#[test]
fn tracker_step_chord_and_roll_share_one_undo() -> TestResult {
    let mut lab = Lab::mount(Song::phrase_lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.click("new-bar")?;
    let Some(Object::Pattern(id)) = lab.session.nav.objects.current(Workspace::Patterns)? else {
        return Err("pattern".into());
    };
    let before = lab.snapshot();
    lab.edit_as("note-editor", "Tracker")?;
    lab.click("note-editor-step-record")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    let rect = lab.ui.bounds(&node)?.ok_or("bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(rect.x() + 90., rect.y() + 32.)?)?;
    for code in [KeyCode::KeyZ, KeyCode::KeyC, KeyCode::KeyB] {
        lab.ui.key_input(code, KeyAction::Press)?;
    }
    for code in [KeyCode::KeyZ, KeyCode::KeyC, KeyCode::KeyB] {
        assert_eq!(before.revision(), lab.revision());
        lab.ui.key_input(code, KeyAction::Release)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    let after = lab.snapshot();
    let chord = Bar::read(&after, id)?;
    assert_eq!(
        chord
            .notes
            .iter()
            .map(|(_, n)| n.pitch.as_u8())
            .collect::<Vec<_>>(),
        [60, 64, 67]
    );
    assert!(
        chord
            .notes
            .iter()
            .all(|(_, n)| n.start.as_u64() == 0 && n.length == STEP)
    );
    lab.edit_as("note-editor", "Piano Roll")?;
    assert_eq!(after.revision(), lab.revision());
    lab.history(pert_ui::KeyChord::primary('z'))?;
    // Undo restores musical state but never reuses allocated note identities.
    let mut undone = before.document().candidate();
    undone.allocation = after.document().data().allocation.clone();
    assert_eq!(undone, lab.snapshot().document().candidate());
    lab.history(pert_ui::KeyChord::primary('z').shifted())?;
    assert_eq!(after.document(), lab.snapshot().document());
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("chord.ptz.zip");
    assert!(matches!(
        lab.session
            .owner
            .borrow()
            .save_native(&path)
            .map_err(app_error)?,
        crate::song::SaveOutcome::Durable
    ));
    let reopened = Song::open_native(&path).map_err(app_error)?;
    assert_eq!(after.document(), reopened.core.snapshot().document());
    Ok(())
}

#[test]
fn tracker_off_grid_velocity_and_view_switch_preserve_native_fields() -> TestResult {
    for (view, key) in [
        (Workspace::Patterns, "note-editor"),
        (Workspace::Arrangement, "embedded-roll"),
    ] {
        let mut data = arrangement::lab()
            .map_err(app_error)?
            .core
            .snapshot()
            .document()
            .candidate();
        let n = &mut data.patterns[0].notes[0];
        let id = n.id;
        n.start = perty_project::notes::ClipTick::new(7);
        n.duration = None;
        n.legato = true;
        n.velocity = perty_project::notes::NoteVelocity::new(
            perty_project::sampling::UnitValue::try_from(0.612345)?,
        );
        let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
        open(&mut lab, view, key)?;
        let before = lab.snapshot();
        lab.edit_as(key, "Tracker")?;
        let node = lab.ui.find_descendant(&lab.root, key)?.ok_or("tracker")?;
        let r = lab.ui.bounds(&node)?.ok_or("bounds")?;
        Driver::new(&mut lab.ui).click_at(Point::new(r.x() + 132., r.y() + 34.)?)?;
        assert_eq!(before.revision(), lab.revision());
        Driver::new(&mut lab.ui).key(KeyCode::Minus)?;
        Driver::new(&mut lab.ui).settle()?;
        let edited = lab.snapshot();
        let mut expected = before.document().candidate();
        let n = expected.patterns[0]
            .notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or("note")?;
        n.velocity = perty_project::notes::NoteVelocity::new(
            perty_project::sampling::UnitValue::try_from(77. / 127.)?,
        );
        assert!(
            expected == edited.document().candidate(),
            "velocity in {key}"
        );
        lab.edit_as(key, "Piano Roll")?;
        lab.history(pert_ui::KeyChord::primary('z'))?;
        assert_eq!(before.document(), lab.snapshot().document());
    }
    Ok(())
}

#[test]
fn tracker_play_cancel_repeat_and_step_advance() -> TestResult {
    let mut lab = Lab::mount(Song::phrase_lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.click("new-bar")?;
    let Some(Object::Pattern(id)) = lab.session.nav.objects.current(Workspace::Patterns)? else {
        return Err("pattern".into());
    };
    let before = lab.revision();
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    Driver::new(&mut lab.ui).key(KeyCode::KeyX)?;
    assert_eq!(before, lab.revision());
    lab.click("note-editor-step-record")?;
    lab.ui.focus(&node)?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Press)?;
    lab.ui.key_input(KeyCode::Escape, KeyAction::Press)?;
    lab.ui.key_input(KeyCode::Escape, KeyAction::Release)?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Release)?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Press)?;
    lab.session.audition.stop()?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Release)?;
    assert_eq!(before, lab.revision());
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Press)?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Repeat)?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Release)?;
    Driver::new(&mut lab.ui).key(KeyCode::KeyX)?;
    Driver::new(&mut lab.ui).settle()?;
    let bar = Bar::read(&lab.snapshot(), id)?;
    assert_eq!(
        bar.notes
            .iter()
            .map(|(_, n)| n.start.as_u64())
            .collect::<Vec<_>>(),
        [0, STEP.as_u64()]
    );
    Ok(())
}

#[test]
fn tracker_loop_accepts_explicit_voice_moves_only() -> TestResult {
    let mut lab = Lab::mount(Song::phrase_lab().map_err(app_error)?)?;
    let r = open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.click("new-bar")?;
    Driver::new(&mut lab.ui).click_at(Point::new(
        r.x() + roll::LEFT + 8.,
        r.y() + roll::TOP + 12.,
    )?)?;
    let rev = lab.revision();
    lab.click("loop-bar")?;
    lab.wait("Rendering Pattern")?;
    lab.edit_as("note-editor", "Tracker")?;
    lab.click("note-editor-follow")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    Driver::new(&mut lab.ui).key(KeyCode::Home)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    assert_eq!(rev, lab.revision());
    Driver::new(&mut lab.ui).key(KeyCode::BracketRight)?;
    assert_ne!(rev, lab.revision());
    let rev = lab.revision();
    lab.wait(&format!("revision {}", rev.ordinal().as_u64()))?;
    assert!(lab.session.audition.looping());
    Driver::new(&mut lab.ui).key(KeyCode::ArrowRight)?;
    Driver::new(&mut lab.ui).key(KeyCode::Minus)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_ne!(rev, lab.revision());
    lab.edit_as("note-editor", "Piano Roll")?;
    assert!(lab.session.audition.looping());
    lab.click("stop-bar")?;
    Ok(())
}

#[test]
fn tracker_lane_hints_and_velocity_share_the_selected_identity() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let before = lab.snapshot();
    let pattern = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
    let (id, original) = Bar::grid(&before, pattern)?.notes[0];
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    Driver::new(&mut lab.ui).key(KeyCode::Home)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    Driver::new(&mut lab.ui).key(KeyCode::BracketRight)?;
    Driver::new(&mut lab.ui).settle()?;
    let assigned = lab.snapshot();
    let lanes = &assigned.document().data().editor.note_lanes;
    assert!(lanes.iter().any(|h| h.note == id && h.lane.as_u8() == 1));
    assert_eq!(
        assigned.document().data().patterns,
        before.document().data().patterns
    );
    Driver::new(&mut lab.ui).key(KeyCode::ArrowRight)?;
    Driver::new(&mut lab.ui).key(KeyCode::Minus)?;
    Driver::new(&mut lab.ui).settle()?;
    let changed = Bar::grid(&lab.snapshot(), pattern)?;
    assert_ne!(changed.note(id)?.velocity, original.velocity);
    lab.edit_as("note-editor", "Piano Roll")?;
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(assigned.document(), lab.snapshot().document());
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(before.document(), lab.snapshot().document());
    Ok(())
}

#[test]
fn tracker_lab_opens_the_pattern_editor() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let song = crate::app::tracker_lab().map_err(app_error)?;
    let source = song.core.snapshot();
    let pattern = &source.document().data().patterns[0];
    assert_eq!(Bar::read(&source, pattern.id)?.notes.len(), 12);
    let root = crate::app::mount_tracker_lab(&mut ui, song, None)?;
    Driver::new(&mut ui).settle()?;
    let node = ui
        .find_descendant(&root, "note-editor-step-record")?
        .ok_or("step entry")?;
    assert!(ui.bounds(&node)?.is_some());
    Ok(())
}

#[test]
fn tracker_colliding_starts_and_overhangs_remain_individually_editable() -> TestResult {
    use perty_project::{
        editor::{NoteLaneIntent, VoiceLaneIndex},
        notes::{ClipTick, TickSpan},
    };
    let mut data = arrangement::lab()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    let pattern = &mut data.patterns[0];
    let id = pattern.id;
    let pitch = pattern.notes[0].pitch;
    for n in &mut pattern.notes {
        n.pitch = pitch;
        n.start = ClipTick::new(7);
        n.duration = Some(TickSpan::new(BAR.as_u64() + 1));
    }
    pattern.note_order.reverse();
    let selected = pattern.note_order[1];
    data.editor.note_lanes = pattern
        .note_order
        .iter()
        .map(|&note| NoteLaneIntent {
            note,
            lane: VoiceLaneIndex::new(0),
        })
        .collect();
    let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let before = lab.snapshot();
    assert_eq!(
        Bar::read(&before, id)?.notes.len(),
        before.document().data().patterns[0].notes.len()
    );
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    Driver::new(&mut lab.ui).key(KeyCode::Home)?;
    let bounds = lab.ui.bounds(&node)?.ok_or("bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(bounds.x() + 90., bounds.y() + 10.)?)?;
    Driver::new(&mut lab.ui).key(KeyCode::Backslash)?;
    Driver::new(&mut lab.ui).key(KeyCode::ArrowRight)?;
    assert_eq!(before.revision(), lab.revision());
    Driver::new(&mut lab.ui).key(KeyCode::Minus)?;
    Driver::new(&mut lab.ui).settle()?;
    let mut expected = before.document().candidate();
    let n = expected.patterns[0]
        .notes
        .iter_mut()
        .find(|n| n.id == selected)
        .ok_or("note")?;
    n.velocity = perty_project::notes::NoteVelocity::new(
        perty_project::sampling::UnitValue::try_from(126. / 127.)?,
    );
    assert!(expected == lab.snapshot().document().candidate());
    use KeyCode::*;
    for key in [
        ArrowRight, Minus, ArrowRight, Minus, ArrowLeft, ArrowLeft, ArrowLeft, Equal,
    ] {
        Driver::new(&mut lab.ui).key(key)?;
    }
    let edited = Bar::grid(&lab.snapshot(), id)?;
    let note = edited.note(selected)?;
    assert_eq!(note.duration, Some(BAR));
    assert_eq!(note.start, ClipTick::new(6));
    assert_eq!(note.pitch.as_u8(), pitch.as_u8() + 1);
    Ok(())
}

#[test]
fn tracker_numeric_entry_keeps_the_other_fields_and_switches_base() -> TestResult {
    use KeyCode::*;
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let pattern = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
    let before = lab.snapshot();
    let (id, original) = Bar::grid(&before, pattern)?.notes[0];
    lab.edit_as("note-editor", "Tracker")?;
    lab.click("note-editor-step-record")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    for key in [Home, ArrowRight, KeyF, KeyF, Enter, Escape, Digit6, KeyC] {
        Driver::new(&mut lab.ui).key(key)?;
    }
    assert_eq!(before.revision(), lab.revision());
    Driver::new(&mut lab.ui).key(Enter)?;
    let v = lab.snapshot();
    let grid = Bar::grid(&v, pattern)?;
    assert_eq!(grid.notes.len(), 4);
    let n = grid.note(id)?;
    assert_eq!(n.velocity.as_unit().as_normalized().as_f32(), 108. / 127.);
    assert_eq!(n.pitch, original.pitch);
    for key in [
        ArrowRight, Digit0, Digit0, ShiftLeft, KeyA, KeyG, KeyD, Enter, ArrowRight, Digit0, KeyC,
        Enter,
    ] {
        Driver::new(&mut lab.ui).key(key)?;
    }
    let hex = lab.snapshot();
    let grid = Bar::grid(&hex, pattern)?;
    assert_eq!(grid.note(id)?.duration.ok_or("length")?.as_u64(), 173);
    assert_eq!(grid.note(id)?.start.as_u64(), 12);
    lab.click("note-editor-hex")?;
    assert_eq!(hex.revision(), lab.revision());
    lab.ui.focus(&node)?;
    for key in [Digit1, Digit5, Enter] {
        Driver::new(&mut lab.ui).key(key)?;
    }
    assert_eq!(
        Bar::grid(&lab.snapshot(), pattern)?
            .note(id)?
            .start
            .as_u64(),
        15
    );
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), hex.document());
    Ok(())
}

#[test]
fn tracker_map_and_scrollbar_move_the_viewport_without_editing() -> TestResult {
    let mut lab = Lab::mount(Song::phrase_lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.click("new-bar")?;
    lab.edit_as("note-editor", "Tracker")?;
    lab.click("note-editor-step-record")?;
    let pattern = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    let r = lab.ui.bounds(&node)?.ok_or("bounds")?;
    let right = r.x() + r.width();
    let bottom = r.y() + r.height();
    let before = lab.revision();
    let cell = Point::new(r.x() + 92., r.y() + 33.)?;
    Driver::new(&mut lab.ui).click_at(Point::new(right - 50., bottom - 12.)?)?;
    assert_eq!(before, lab.revision());
    Driver::new(&mut lab.ui).click_at(cell)?;
    Driver::new(&mut lab.ui).key(KeyCode::KeyZ)?;
    let bar = Bar::grid(&lab.snapshot(), pattern)?;
    assert!(bar.notes[0].1.start.as_u64() > 0);
    let after = lab.revision();
    Driver::new(&mut lab.ui).drag(
        Point::new(right - 4., bottom - 10.)?,
        Point::new(right - 4., r.y() + 24.)?,
    )?;
    assert_eq!(lab.revision(), after);
    Driver::new(&mut lab.ui).click_at(cell)?;
    Driver::new(&mut lab.ui).key(KeyCode::KeyC)?;
    assert_eq!(
        Bar::grid(&lab.snapshot(), pattern)?.notes[0]
            .1
            .start
            .as_u64(),
        0
    );
    let revision = lab.revision();
    Driver::new(&mut lab.ui).drag(
        Point::new(right - 50., bottom - 105.)?,
        Point::new(right - 50., bottom - 12.)?,
    )?;
    assert_eq!(lab.revision(), revision);
    Driver::new(&mut lab.ui).click_at(cell)?;
    Driver::new(&mut lab.ui).key(KeyCode::KeyX)?;
    let final_bar = Bar::grid(&lab.snapshot(), pattern)?;
    assert_eq!(final_bar.notes.len(), 3);
    assert_eq!(final_bar.notes[2].1.start, bar.notes[0].1.start);
    Ok(())
}

#[test]
fn tracker_margin_and_rapid_edits_keep_focus() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let pattern = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
    let (id, original) = Bar::grid(&lab.snapshot(), pattern)?.notes[0];
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    let r = lab.ui.bounds(&node)?.ok_or("bounds")?;
    lab.ui.focus(&node)?;
    Driver::new(&mut lab.ui).key(KeyCode::Home)?;
    let margin = 76. + ((r.width() - 76.) / 222.).floor() * 222.;
    assert!(margin + 18. < r.width());
    Driver::new(&mut lab.ui).click_at(Point::new(r.x() + margin + 2., r.y() + 34.)?)?;
    for _ in 0..2 {
        lab.ui.key_input(KeyCode::Equal, KeyAction::Press)?;
        lab.ui.key_input(KeyCode::Equal, KeyAction::Release)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(
        Bar::grid(&lab.snapshot(), pattern)?.note(id)?.pitch.as_u8(),
        original.pitch.as_u8() + 2
    );
    Driver::new(&mut lab.ui).key(KeyCode::Tab)?;
    assert_ne!(lab.ui.focused().as_ref(), Some(&node));
    Ok(())
}

#[test]
fn tracker_multi_selection_keeps_the_edited_note_focused() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    let pattern = lab.session.nav.objects.pattern()?.get()?.ok_or("pattern")?;
    let before = Bar::grid(&lab.snapshot(), pattern)?;
    let (id, original) = before.notes[1];
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.key(KeyCode::Home)?;
    let spacing = before
        .source
        .document()
        .data()
        .editor
        .row_grid
        .ticks_per_row
        .as_u64();
    for _ in 0..original.start.as_u64() / spacing {
        driver.key(KeyCode::ArrowDown)?;
    }
    driver.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.key(KeyCode::Minus)?;
    driver.key(KeyCode::Minus)?;
    let after = Bar::grid(&lab.snapshot(), pattern)?;
    assert_eq!(after.note(id)?.pitch.as_u8(), original.pitch.as_u8() - 2);
    Ok(())
}

#[test]
fn tracker_range_velocity_is_one_history_step_in_both_editors() -> TestResult {
    use KeyCode::*;
    for (view, key) in [
        (Workspace::Patterns, "note-editor"),
        (Workspace::Arrangement, "embedded-roll"),
    ] {
        let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
        open(&mut lab, view, key)?;
        lab.edit_as(key, "Tracker")?;
        let node = lab.ui.find_descendant(&lab.root, key)?.ok_or("tracker")?;
        lab.ui.focus(&node)?;
        let before = lab.snapshot();
        for code in [Home, ArrowRight] {
            Driver::new(&mut lab.ui).key(code)?;
        }
        lab.ui.key_input(ShiftLeft, KeyAction::Press)?;
        lab.ui.key_input(End, KeyAction::Press)?;
        lab.ui.key_input(End, KeyAction::Release)?;
        lab.ui.key_input(ShiftLeft, KeyAction::Release)?;
        for code in [Digit3, Digit1, Enter] {
            Driver::new(&mut lab.ui).key(code)?;
        }
        let after = lab.snapshot();
        let notes = &after.document().data().patterns[0].notes;
        assert!(
            notes.len() > 1
                && notes
                    .iter()
                    .all(
                        |n| (n.velocity.as_unit().as_normalized().as_f32() - 49. / 127.).abs()
                            < f32::EPSILON
                    )
        );
        lab.history(pert_ui::KeyChord::primary('z'))?;
        assert_eq!(before.document(), lab.snapshot().document());
    }
    Ok(())
}

#[test]
fn a_key_outside_the_range_does_not_silence_the_rest_of_the_chord() -> TestResult {
    let mut song = arrangement::lab().map_err(app_error)?;
    let mut data = song.core.snapshot().document().candidate();
    for instrument in &mut data.instruments {
        instrument.performance.key_range = serde_json::from_str(r#"{"low":61,"high":127}"#)?;
    }
    song = Song::of(data).map_err(app_error)?;
    let mut lab = Lab::mount(song)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    lab.ui.key_input(KeyCode::KeyZ, KeyAction::Press)?;
    assert!(lab.session.audition.held().is_none());
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Press)?;
    assert_eq!(
        lab.session.audition.held().map(|(_, note)| note.as_u8()),
        Some(64)
    );
    lab.ui.key_input(KeyCode::KeyZ, KeyAction::Release)?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Release)?;
    assert!(lab.session.audition.held().is_none());
    Ok(())
}

#[test]
fn a_new_key_sounds_after_panic_stopped_a_held_one() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    lab.ui.key_input(KeyCode::KeyZ, KeyAction::Press)?;
    lab.session.audition.stop()?;
    assert!(lab.session.audition.held().is_none());
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Press)?;
    assert_eq!(
        lab.session.audition.held().map(|(_, note)| note.as_u8()),
        Some(64)
    );
    lab.ui.key_input(KeyCode::KeyZ, KeyAction::Release)?;
    lab.ui.key_input(KeyCode::KeyC, KeyAction::Release)?;
    assert!(lab.session.audition.held().is_none());
    Ok(())
}

#[test]
fn a_chord_outside_a_loop_is_held_until_its_last_key() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    open(&mut lab, Workspace::Patterns, "note-editor")?;
    lab.edit_as("note-editor", "Tracker")?;
    let node = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("tracker")?;
    lab.ui.focus(&node)?;
    for code in [KeyCode::KeyZ, KeyCode::KeyC, KeyCode::KeyB] {
        lab.ui.key_input(code, KeyAction::Press)?;
    }
    lab.wait("Rendering")?;
    // The first key leaves before the others.
    for code in [KeyCode::KeyZ, KeyCode::KeyC] {
        lab.ui.key_input(code, KeyAction::Release)?;
        assert!(lab.session.audition.held().is_some(), "{code:?}");
    }
    lab.ui.key_input(KeyCode::KeyB, KeyAction::Release)?;
    assert!(lab.session.audition.held().is_none());
    Ok(())
}
