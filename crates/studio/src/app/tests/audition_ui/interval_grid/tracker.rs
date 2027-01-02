//! Exercise both presentations against the mounted document and real history.
use super::*;
use perty_core::{midi::MidiNote, units::Milliseconds};
mod song;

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
    let map_bottom = bottom - pert_ui::ScrollbarMetrics::STANDARD.lane();
    let before = lab.revision();
    let cell = Point::new(r.x() + 92., r.y() + 33.)?;
    Driver::new(&mut lab.ui).click_at(Point::new(right - 50., map_bottom - 12.)?)?;
    assert_eq!(before, lab.revision());
    Driver::new(&mut lab.ui).click_at(cell)?;
    Driver::new(&mut lab.ui).key(KeyCode::KeyZ)?;
    let bar = Bar::grid(&lab.snapshot(), pattern)?;
    assert!(bar.notes[0].1.start.as_u64() > 0);
    let after = lab.revision();
    Driver::new(&mut lab.ui).drag(
        Point::new(right - 4., map_bottom - 10.)?,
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
        Point::new(right - 50., map_bottom - 105.)?,
        Point::new(right - 50., map_bottom - 12.)?,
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
    let margin = 76. + ((r.width() - 76.) / 286.).floor() * 286.;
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

const EDITORS: [(Workspace, &str); 2] = [
    (Workspace::Patterns, "note-editor"),
    (Workspace::Arrangement, "embedded-roll"),
];

/// Opens the Tracker of the first pattern in `lab`, with the cursor on its first note.
fn on_first_note(
    lab: &mut Lab,
    (view, key): (Workspace, &str),
) -> Result<pert_ui::WidgetId, Box<dyn std::error::Error>> {
    open(lab, view, key)?;
    lab.edit_as(key, "Tracker")?;
    let node = lab.ui.find_descendant(&lab.root, key)?;
    let node = node.ok_or("tracker")?;
    lab.ui.focus(&node)?;
    keys(lab, &[KeyCode::Home])?;
    Ok(node)
}

fn keys(lab: &mut Lab, codes: &[KeyCode]) -> TestResult {
    let mut driver = Driver::new(&mut lab.ui);
    for code in codes {
        driver.key(*code)?;
    }
    driver.settle()?;
    Ok(())
}

fn with_shift(lab: &mut Lab, code: KeyCode) -> TestResult {
    Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::named(code).shifted(), code)?;
    Ok(())
}

fn notes(lab: &Lab) -> Vec<perty_project::notes::Note> {
    lab.snapshot().document().data().patterns[0].notes.clone()
}

#[test]
fn tracker_commands_are_typed_chosen_and_cleared_one_at_a_time() -> TestResult {
    EDITORS
        .into_iter()
        .try_for_each(check_commands_are_typed_chosen_and_cleared_one_at_a_time)
}

fn check_commands_are_typed_chosen_and_cleared_one_at_a_time(
    editor: (Workspace, &str),
) -> TestResult {
    use KeyCode::*;
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    let node = on_first_note(&mut lab, editor)?;
    let start = lab.snapshot();
    keys(&mut lab, &[ArrowRight; 4])?;
    // A is a command here and neither a pitch nor a hexadecimal digit. It waits for Enter.
    keys(&mut lab, &[KeyA, Digit1, Digit5, Digit0])?;
    assert_eq!(lab.revision(), start.revision());
    keys(&mut lab, &[Enter])?;
    let accent = |n: &perty_project::notes::Note| {
        let level = n.expression.as_ref()?.accent?;
        Some(level.as_gain().as_f32())
    };
    assert_eq!(accent(&notes(&lab)[0]), Some(1.5));
    keys(&mut lab, &[KeyH, KeyL, KeyS, KeyV])?;
    // Delete takes back what was typed, and not the command that the note has.
    let typed = lab.revision();
    keys(&mut lab, &[KeyP, Digit5, Delete])?;
    assert_eq!(lab.revision(), typed);
    // Without a number, a level gets its usual value.
    keys(&mut lab, &[KeyG, Enter])?;
    let full = notes(&lab)[0].clone();
    let expression = full.expression.as_ref().ok_or("expression")?;
    assert!(full.legato && full.glide.is_some());
    assert!(expression.ghost && expression.vibrato.is_some() && expression.gate.is_some());
    assert_eq!(
        notes(&lab)[1..],
        start.document().data().patterns[0].notes[1..]
    );

    // The cursor is on G. Right goes to H, and Delete takes only that one.
    keys(&mut lab, &[ArrowRight, Delete])?;
    let mut expected = full.clone();
    expected.expression.as_mut().ok_or("expression")?.ghost = false;
    assert_eq!(notes(&lab)[0], expected);
    // That leaves the cursor on L, two to the right of A, whose level moves by one percent.
    keys(&mut lab, &[ArrowLeft, ArrowLeft, Equal])?;
    assert_eq!(accent(&notes(&lab)[0]), Some(1.51));
    let edited = lab.revision();
    keys(&mut lab, &[Digit9, Backspace, Digit8, Escape])?;
    keys(&mut lab, &[KeyP, Digit1, Digit0, Digit1, Enter])?;
    assert_eq!(lab.revision(), edited, "101 % is refused");
    keys(&mut lab, &[Backspace, Enter])?;
    let chance = notes(&lab)[0]
        .expression
        .as_ref()
        .and_then(|e| e.probability);
    assert_eq!(chance.map(|v| v.as_normalized().as_f32()), Some(0.1));
    for _ in 0..9 {
        lab.history(pert_ui::KeyChord::primary('z'))?;
    }
    assert_eq!(lab.snapshot().document(), start.document());

    // Enter shows the command in the Inspector, on the page that has it.
    lab.ui.focus(&node)?;
    keys(&mut lab, &[Enter])?;
    let shown = |lab: &mut Lab, key: &str| -> Result<bool, Box<dyn std::error::Error>> {
        let field = lab.ui.find_descendant(&lab.root, key)?;
        Ok(field.is_some_and(|id| lab.ui.bounds(&id).is_ok_and(|b| b.is_some())))
    };
    assert!(shown(&mut lab, "music-accent")?);
    lab.ui.focus(&node)?;
    keys(&mut lab, &[KeyO, Enter])?;
    assert!(notes(&lab)[0].ornament.is_some());
    assert!(shown(&mut lab, "music-ornament")? && !shown(&mut lab, "music-accent")?);
    Ok(())
}

#[test]
fn tracker_commands_apply_to_a_range_in_one_step() -> TestResult {
    EDITORS
        .into_iter()
        .try_for_each(check_commands_apply_to_a_range_in_one_step)
}

fn check_commands_apply_to_a_range_in_one_step(editor: (Workspace, &str)) -> TestResult {
    use KeyCode::*;
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    on_first_note(&mut lab, editor)?;
    let start = lab.snapshot();
    keys(&mut lab, &[ArrowRight; 4])?;
    keys(&mut lab, &[KeyL])?;
    let one = lab.snapshot();
    with_shift(&mut lab, End)?;
    // One of them has it already, so L gives it to the rest before it takes it from all.
    for on in [true, false] {
        keys(&mut lab, &[KeyL])?;
        assert!(notes(&lab).iter().all(|n| n.legato == on));
    }
    lab.history(pert_ui::KeyChord::primary('z'))?;
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), one.document());
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), start.document());
    Ok(())
}

#[test]
fn tracker_copies_one_column_to_other_notes() -> TestResult {
    EDITORS
        .into_iter()
        .try_for_each(check_copies_one_column_to_other_notes)
}

fn check_copies_one_column_to_other_notes(editor: (Workspace, &str)) -> TestResult {
    use KeyCode::*;
    let copy = |lab: &mut Lab| -> TestResult {
        Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('c'), KeyC)?;
        Ok(())
    };
    let paste = |lab: &mut Lab| -> TestResult {
        Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('v'), KeyV)?;
        Driver::new(&mut lab.ui).settle()?;
        Ok(())
    };
    let level = |n: &perty_project::notes::Note| {
        (n.velocity.as_unit().as_normalized().as_f32() * 127.).round()
    };
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    on_first_note(&mut lab, editor)?;
    let start = lab.snapshot();
    let count = notes(&lab).len();
    // One velocity fills the range, in one step, and nothing else changes.
    keys(&mut lab, &[ArrowRight, Digit3, Digit1, Enter])?;
    copy(&mut lab)?;
    with_shift(&mut lab, End)?;
    paste(&mut lab)?;
    let mut expected = start.document().data().patterns[0].notes.clone();
    let velocity = notes(&lab)[0].velocity;
    expected.iter_mut().for_each(|n| n.velocity = velocity);
    assert_eq!(notes(&lab), expected);
    lab.history(pert_ui::KeyChord::primary('z'))?;

    // Notes that Ctrl+A marks are all changed.
    Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('a'), KeyA)?;
    paste(&mut lab)?;
    assert_eq!(notes(&lab), expected);
    lab.history(pert_ui::KeyChord::primary('z'))?;

    // Several keep their distance. The first two go to the second and the third.
    // The Tracker has a row for every 120 ticks here.
    let row = |lab: &Lab, i: usize| notes(lab)[i].start.as_u64() / 120;
    let gap = usize::try_from(row(&lab, 1) - row(&lab, 0))?;
    keys(&mut lab, &[Home])?;
    keys(&mut lab, &vec![ArrowDown; gap])?;
    keys(&mut lab, &[Digit4, Digit0, Enter, Home])?;
    for _ in 0..gap {
        with_shift(&mut lab, ArrowDown)?;
    }
    let before: Vec<_> = notes(&lab).iter().map(level).collect();
    assert_eq!(before[..3], [49., 64., 127.]);
    copy(&mut lab)?;
    keys(&mut lab, &[ArrowDown, ArrowUp])?;
    paste(&mut lab)?;
    let after: Vec<_> = notes(&lab).iter().map(level).collect();
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1..3], before[..2]);
    assert_eq!(after[3..count], before[3..count]);

    // The copied column goes to the same column only.
    let revision = lab.revision();
    keys(&mut lab, &[ArrowRight])?;
    paste(&mut lab)?;
    assert_eq!(lab.revision(), revision);

    // The command column takes everything about how the note is played.
    keys(
        &mut lab,
        &[Home, ArrowRight, ArrowRight, KeyS, KeyP, Digit5, Enter],
    )?;
    copy(&mut lab)?;
    with_shift(&mut lab, End)?;
    paste(&mut lab)?;
    let all = notes(&lab);
    assert!(all[0].glide.is_some() && all[0].expression.is_some());
    assert!(
        all.iter()
            .all(|n| n.glide == all[0].glide && n.expression == all[0].expression)
    );
    assert_eq!(all.iter().map(level).collect::<Vec<_>>(), after);
    Ok(())
}

#[test]
fn a_pitch_that_a_glide_cannot_reach_is_refused_for_the_whole_paste() -> TestResult {
    use KeyCode::*;
    // From C0 the glide would be longer than the engine plays. From C4 it is not.
    for (editor, from, refused) in [
        (EDITORS[0], 12, true),
        (EDITORS[1], 12, true),
        (EDITORS[0], 60, false),
    ] {
        let song = arrangement::lab().map_err(app_error)?;
        let mut data = song.core.snapshot().document().candidate();
        let notes = &mut data.patterns[0].notes;
        notes[0].pitch = MidiNote::new(120)?;
        notes[2].glide = Some(perty_project::notes::NoteGlide {
            from: perty_project::notes::GlideFrom::Pitch(MidiNote::new(from)?),
            time: perty_project::values::NoteTime::try_from(Milliseconds::new(50.)?)?,
            interpolation: perty_project::notes::GlideInterpolation::Continuous,
        });
        let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
        on_first_note(&mut lab, editor)?;
        let revision = lab.revision();
        for (letter, code) in [('c', KeyC), ('a', KeyA), ('v', KeyV)] {
            Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary(letter), code)?;
        }
        assert_eq!(lab.revision() == revision, refused);
    }
    Ok(())
}

#[test]
fn copied_notes_become_new_notes_in_another_voice() -> TestResult {
    EDITORS.into_iter().try_for_each(|editor| {
        use KeyCode::*;
        let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
        on_first_note(&mut lab, editor)?;
        let start = notes(&lab);
        let last = usize::try_from(start[2].start.as_u64() / 120)?;
        for _ in 0..last {
            with_shift(&mut lab, ArrowDown)?;
        }
        Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('c'), KeyC)?;
        // To the first row of the second voice, beside the originals.
        keys(&mut lab, &[Home])?;
        keys(&mut lab, &[ArrowRight; 5])?;
        let before = lab.revision();
        Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('v'), KeyV)?;
        Driver::new(&mut lab.ui).settle()?;
        let after = notes(&lab);
        assert_eq!(after.len(), start.len() + 3);
        assert_eq!(after[..start.len()], start);
        let snapshot = lab.snapshot();
        let lanes = &snapshot.document().data().editor.note_lanes;
        for (new, old) in after[start.len()..].iter().zip(&start) {
            let mut same = old.clone();
            same.id = new.id;
            assert_eq!(*new, same);
            let lane = lanes.iter().find(|lane| lane.note == new.id);
            assert_eq!(lane.ok_or("lane")?.lane.as_u8(), 1);
        }
        assert_ne!(lab.revision(), before);
        // The new notes are selected, and Delete removes them with their voices.
        keys(&mut lab, &[Delete])?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(notes(&lab), start);
        assert!(
            lab.snapshot()
                .document()
                .data()
                .editor
                .note_lanes
                .is_empty()
        );
        lab.history(pert_ui::KeyChord::primary('z'))?;
        assert_eq!(notes(&lab), after);
        lab.history(pert_ui::KeyChord::primary('z'))?;
        assert_eq!(notes(&lab), start);
        assert!(
            lab.snapshot()
                .document()
                .data()
                .editor
                .note_lanes
                .is_empty()
        );
        Ok(())
    })
}
