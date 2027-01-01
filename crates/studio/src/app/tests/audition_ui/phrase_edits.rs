use super::*;

#[test]
fn edit_with_confidence() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut song = Song::connection_lab().map_err(app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(app_error)?;
    let mut lab = Lab::mount_at(song, Some(dir.path().join("patch.ptz.zip")))?;
    let undo = pert_ui::KeyChord::primary('z');
    let redo = undo.shifted();
    let original = lab.snapshot();
    let initial_audio = lab.audio()?;
    lab.latch()?;
    let first = lab.drag_cutoff(-12.)?;
    let end = first.offset(0., -20.)?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    lab.wait_settings()?;
    let edited = lab.snapshot();
    let audio = lab.audio()?;
    assert!(audio != initial_audio, "Cutoff did not affect A4");
    lab.history(undo)?;
    lab.wait_settings()?;
    assert_eq!(lab.snapshot().document(), original.document());
    lab.history(redo)?;
    assert_eq!(lab.snapshot().document(), edited.document());

    lab.click("connections")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.type_text("Disconnect Oscillator 1 · Out → Filter 1 · In")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    // The key plays on in the last patch that can sound.
    lab.wait("as before the last change")?;
    assert!(lab.session.audition.held().is_some());
    let disconnected = lab.snapshot();
    assert!(crate::audition_tests::prepare(&disconnected).is_err());
    lab.history(undo)?;
    assert_eq!(lab.snapshot().document(), edited.document());
    lab.history(redo)?;
    assert_eq!(lab.snapshot().document(), disconnected.document());
    lab.history(undo)?;
    assert_eq!(lab.snapshot().document(), edited.document());

    let saved = lab.revision();
    crate::test_files::save_and_reopen(&mut lab.ui, &lab.root).map_err(app_error)?;
    lab.session = lab.commands.session()?;
    lab.root = lab.session.nav.root.borrow().clone().ok_or("new root")?;
    assert_ne!(lab.revision().instance(), saved.instance());
    assert_eq!(lab.snapshot().document(), edited.document());
    assert!(lab.audio()? == audio, "Reopening changed A4");
    let song = &lab.session.owner;
    assert!(!song.borrow().has_unsaved_changes().map_err(app_error)?);
    assert_eq!(song.borrow().core.history_len().map_err(app_error)?, 0);
    assert!(
        song.borrow_mut()
            .write_field_json(
                saved.expected(),
                perty_project::identity::NodeId::try_from(43)?,
                "/cutoff",
                "500",
            )
            .is_err()
    );
    assert_eq!(lab.snapshot().document(), edited.document());
    lab.latch()?;
    lab.click("audition-panic")?;
    lab.stopped()
}

#[test]
fn piano_roll_edits_one_bar_and_loops_the_next_revision() -> TestResult {
    use crate::app::{
        objects::Object,
        phrase::Bar,
        preview::Workspace,
        roll::{LEFT, TOP},
        workspace::{Editor, Visit},
    };
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::mount_at(
        Song::phrase_lab().map_err(app_error)?,
        Some(dir.path().join("bar.ptz.zip")),
    )?;
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Preview(Workspace::Patterns),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("new-bar")?;
    let Some(Object::Pattern(id)) = lab.session.nav.objects.current(Workspace::Patterns)? else {
        return Err("pattern".into());
    };
    let editor = lab
        .ui
        .find_descendant(&lab.root, "note-editor")?
        .ok_or("roll")?;
    let r = lab.ui.bounds(&editor)?.ok_or("bounds")?;
    let point = |x: f32, y: f32| {
        Point::new(
            r.x() + LEFT + x * (r.width() - LEFT) / 16.,
            r.y() + TOP + y * (r.height() - TOP) / 13.,
        )
    };
    let drag = |lab: &mut Lab, a: Point, b: Point| -> TestResult {
        pointer(&mut lab.ui, a, PointerKind::Press(PointerButton::Primary))?;
        pointer(&mut lab.ui, b, PointerKind::Move)?;
        pointer(&mut lab.ui, b, PointerKind::Release(PointerButton::Primary))?;
        Driver::new(&mut lab.ui).settle()?;
        Ok(())
    };
    let a = point(0.5, 3.5)?;
    drag(&mut lab, a, a)?;
    let before = Bar::read(&lab.snapshot(), id)?;
    let (note, first) = before.notes.first().ok_or("missing first note")?;
    assert_eq!(first.pitch.as_u8(), 69);
    lab.click("loop-bar")?;
    lab.wait("Rendering Pattern")?;
    lab.click("loop-bar")?;
    lab.wait("Stop the current loop")?;
    let b = point(2.5, 5.5)?;
    drag(&mut lab, a, b)?;
    drag(&mut lab, point(2.97, 5.5)?, point(5.5, 5.5)?)?;
    let edited = Bar::read(&lab.snapshot(), id)?;
    let (same, tone) = edited.notes.first().ok_or("lost note")?;
    assert_eq!(same, note);
    assert_eq!(
        (
            tone.start.as_u64(),
            tone.pitch.as_u8(),
            tone.length.as_u64()
        ),
        (480, 67, 960)
    );
    lab.wait(&format!("revision {}", lab.revision().ordinal().as_u64()))?;
    let revision = lab.revision();
    lab.click("note-editor-poly")?; // Exercise monophonic overlap rejection.
    let overlap = point(3.5, 3.5)?;
    drag(&mut lab, overlap, overlap)?;
    assert_eq!(lab.revision(), revision);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(
        Bar::read(&lab.snapshot(), id)?.notes[0].1.length,
        first.length
    );
    lab.history(pert_ui::KeyChord::primary('z').shifted())?;
    assert_eq!(Bar::read(&lab.snapshot(), id)?.notes, edited.notes);
    pointer(&mut lab.ui, b, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut lab.ui, a, PointerKind::Move)?;
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    pointer(&mut lab.ui, a, PointerKind::Release(PointerButton::Primary))?;
    assert_eq!(Bar::read(&lab.snapshot(), id)?.notes, edited.notes);
    lab.click("stop-bar")?;
    lab.wait("stopped")?;
    lab.click("loop-bar")?;
    lab.wait("Rendering Pattern")?;
    crate::test_files::save_and_reopen(&mut lab.ui, &lab.root).map_err(app_error)?;
    lab.wait("stopped")?;
    lab.session = lab.commands.session()?;
    lab.root = lab
        .session
        .nav
        .root
        .borrow()
        .clone()
        .ok_or("reopened root")?;
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Object(Object::Pattern(id)),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("loop-bar")?;
    lab.wait("Rendering Pattern")?;
    lab.click("new-bar")?;
    lab.wait("Project changed outside the playing notes")?;
    assert_eq!(Bar::read(&lab.snapshot(), id)?.notes, edited.notes);
    Ok(())
}
