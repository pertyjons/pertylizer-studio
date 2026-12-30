use super::*;

#[test]
fn held_cutoff_follows_mcp_undo_and_redo() -> TestResult {
    use perty_project::authoring::operations::HistoryDirection;
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let held = lab.session.audition.held();
    crate::mcp::write_for_test(
        lab.session.owner.clone(),
        perty_project::identity::NodeId::try_from(43)?,
        "/cutoff",
        "821.0",
    )
    .map_err(app_error)?;
    lab.wait("Cutoff 821 Hz applied")?;
    for (direction, expected) in [
        (HistoryDirection::Undo, "1200"),
        (HistoryDirection::Redo, "821"),
    ] {
        {
            let mut song = lab.session.owner.borrow_mut();
            let revision = song.core.snapshot().revision();
            song.core
                .change_history(revision.expected(), direction)
                .map_err(app_error)?;
        }
        lab.wait(&format!("Cutoff {expected} Hz applied"))?;
        assert_eq!(lab.session.audition.held(), held);
        assert!(lab.session.audition.hold().get()?);
    }
    lab.click("keyboard-hold")?;
    lab.wait("Released")
}

#[test]
fn cutoff_drag_reports_an_inaudible_value_and_recovers() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let before = lab.revision();
    let end = lab.drag_cutoff(-16.)?;
    // The dial tops out at 20 kHz. Simulate a 32 kHz output at the UI boundary.
    lab.session
        .audition
        .simulate_preview_rate(perty_core::units::DeviceSampleRate::new(32_000)?);
    pointer(&mut lab.ui, end.offset(0., -800.)?, PointerKind::Move)?;
    lab.wait("At or above Nyquist")?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    assert!(!lab.session.audition.status().get()?.contains("Nyquist"));
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    lab.wait("Cutoff 1200 Hz restored")?;
    assert_eq!(lab.revision(), before);
    Ok(())
}

#[test]
fn cutoff_drag_preview_escapes_without_a_document_change() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let before = lab.revision();
    let held = lab.session.audition.held();
    let end = lab.drag_cutoff(-16.)?;
    assert_eq!(lab.revision(), before);
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    lab.wait("Cutoff 1200 Hz restored")?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(lab.revision(), before);
    assert_eq!(lab.session.audition.held(), held);
    Ok(())
}

#[test]
fn cutoff_drag_preview_cannot_overwrite_a_newer_commit() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let end = lab.drag_cutoff(-16.)?;
    lab.cutoff("735")?;
    lab.wait("Cutoff 735 Hz applied")?;
    let committed = lab.revision();
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    // Delivery is asynchronous. A stale restore must neither have arrived
    // nor be waiting in the worker when we check the displayed value.
    assert!(!lab.session.audition.awaiting_cutoff());
    assert_eq!(lab.revision(), committed);
    assert!(
        lab.session
            .audition
            .status()
            .get()?
            .contains("Cutoff 735 Hz applied")
    );
    Ok(())
}

#[test]
fn cutoff_drag_preview_survives_neither_focus_loss_nor_panic() -> TestResult {
    for panic in [false, true] {
        let mut lab = Lab::open(true)?;
        lab.latch()?;
        let initial = lab.revision();
        lab.drag_cutoff(-18.)?;
        if panic {
            lab.session.audition.stop()?;
            lab.ui.cancel_input()?;
            lab.wait("stopped")?;
            lab.stopped()?;
        } else {
            lab.ui.cancel_input()?;
            lab.wait("Cutoff 1200 Hz restored")?;
        }
        assert_eq!(lab.revision(), initial);
    }
    Ok(())
}

#[test]
fn cutoff_drag_preview_continues_across_an_unrelated_filter_edit() -> TestResult {
    // Change another filter without resynchronizing the dragged parameter.
    let project = crate::audition_tests::two_filters().map_err(app_error)?;
    let mut lab = Lab::mount(Song::of(serde_json::from_value(project)?).map_err(app_error)?)?;
    lab.latch()?;
    let end = lab.drag_cutoff(20.)?;
    let before = lab.revision();
    lab.session
        .owner
        .borrow_mut()
        .write_field_json(
            before.expected(),
            perty_project::identity::NodeId::try_from(55)?,
            "/cutoff",
            "850",
        )
        .map_err(app_error)?;
    lab.wait("Cutoff 850 Hz applied")?;
    let latest = lab.revision();
    let end = end.offset(0., 5.)?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    lab.wait("Hz preview")?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    lab.wait("Hz applied · Filter 43")?;
    assert_eq!(
        lab.revision().ordinal().as_u64(),
        latest.ordinal().as_u64() + 1
    );
    assert!(lab.session.audition.held().is_some());
    Ok(())
}

#[test]
fn cutoff_drag_preview_rejection_restores_the_original_filter() -> TestResult {
    let project = crate::audition_tests::two_filters().map_err(app_error)?;
    let mut lab = Lab::mount(Song::of(serde_json::from_value(project)?).map_err(app_error)?)?;
    lab.latch()?;
    let end = lab.drag_cutoff(20.)?;
    let before = lab.revision();
    // Race a write against a proposal already submitted to the UI mailbox.
    lab.ui.pointer_input(PointerEvent::new(
        end,
        PointerKind::Release(PointerButton::Primary),
    ))?;
    assert_eq!(lab.revision(), before);
    lab.session
        .owner
        .borrow_mut()
        .write_field_json(
            before.expected(),
            perty_project::identity::NodeId::try_from(55)?,
            "/cutoff",
            "850",
        )
        .map_err(app_error)?;
    let latest = lab.revision();
    lab.wait("Cutoff 8000 Hz restored")?;
    assert_eq!(lab.revision(), latest);
    assert!(lab.session.audition.held().is_some());
    Ok(())
}

#[test]
fn cutoff_drag_preview_commits_one_undo_step() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let before = lab.revision();
    let first = lab.drag_cutoff(-12.)?;
    let initial = lab.session.audition.status().get()?;
    let end = first.offset(0., -20.)?;
    pointer(&mut lab.ui, end, PointerKind::Move)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while lab.session.audition.status().get()? == initial {
        assert!(Instant::now() < deadline);
        Driver::new(&mut lab.ui).settle()?;
        std::thread::sleep(Duration::from_millis(2));
    }
    lab.wait("Hz preview")?;
    assert_eq!(lab.revision(), before);
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    lab.wait("Hz applied")?;
    let after = lab.revision();
    assert_eq!(after.ordinal().as_u64(), before.ordinal().as_u64() + 1);
    lab.session
        .owner
        .borrow_mut()
        .core
        .change_history(
            after.expected(),
            perty_project::authoring::operations::HistoryDirection::Undo,
        )
        .map_err(app_error)?;
    lab.wait("Cutoff 1200 Hz applied")?;
    Ok(())
}

#[test]
fn cutoff_drag_and_release_flood_keep_the_latest_value() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let end = lab.drag_cutoff(-16.)?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    lab.wait("Hz applied")?;
    assert!(lab.session.audition.held().is_some());
    for hz in 500..560 {
        lab.cutoff(&hz.to_string())?;
    }
    lab.click("keyboard-hold")?;
    for hz in 560..590 {
        lab.cutoff(&hz.to_string())?;
    }
    lab.wait("Released")?;
    lab.wait("Cutoff 589 Hz applied")?;
    lab.stopped()
}

#[test]
fn panic_keeps_a_committed_cutoff_and_new_preview_rejects_nyquist() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    lab.cutoff("913.0")?;
    lab.session.audition.stop()?;
    // The edit is in the project, so nothing was cancelled.
    lab.wait("Preview stopped")?;
    assert!(!lab.session.audition.status().get()?.contains("cancelled"));
    lab.latch()?;
    lab.cutoff("24000.0")?;
    lab.wait("Nyquist")?;
    assert!(
        lab.session
            .audition
            .status()
            .get()?
            .contains("Rendering: Cutoff")
    );
    lab.stopped()
}

#[test]
fn existing_out_of_band_cutoff_is_rejected_before_preview() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.cutoff("24000")?;
    lab.press()?;
    lab.up()?;
    lab.wait("cutoff is outside its executable range")?;
    lab.stopped()
}
