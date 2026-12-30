use super::*;

#[test]
fn audio_toggle_preserves_idle_hold_and_stops_an_active_gesture() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.click("keyboard-hold")?;
    for expected in [true, false] {
        lab.click("audio-status")?;
        assert_eq!(lab.session.audition.audio().get()?, expected);
        assert!(lab.session.audition.hold().get()?);
    }
    lab.press()?;
    lab.up()?;
    lab.wait("Rendering")?;
    lab.click("audio-status")?;
    lab.stopped()?;
    lab.wait("stopped")
}

#[test]
fn audio_toggle_stops_the_tail_without_disarming_the_next_hold() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    lab.click("keyboard-hold")?;
    lab.wait("Released")?;
    lab.click("keyboard-hold")?;
    lab.click("audio-status")?;
    lab.wait("stopped")?;
    assert!(lab.session.audition.hold().get()?);
    lab.click("audition-panic")?;
    lab.stopped()
}

#[test]
fn hold_releases_on_toggle_and_panic() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    lab.click("keyboard-hold")?;
    lab.wait("Released")?;
    lab.stopped()?;
    lab.latch()?;
    lab.click("audition-panic")?;
    lab.stopped()?;
    lab.wait("stopped")?;
    Ok(())
}

#[test]
fn release_outside_and_capture_loss_reach_the_preview() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.press()?;
    lab.wait("Rendering")?;
    lab.up()?;
    lab.wait("Released")?;
    lab.stopped()?;
    lab.press()?;
    lab.wait("Rendering")?;
    lab.ui.cancel_input()?;
    lab.wait("stopped")?;
    lab.stopped()
}

#[test]
fn hide_detach_and_redock_cancel_a_latch() -> TestResult {
    detached_latch(false)
}

#[test]
fn closing_detached_keyboard_cancels_a_latch() -> TestResult {
    detached_latch(true)
}

fn detached_latch(close: bool) -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    global_tools::click(&mut lab.ui, &lab.root, "Keyboard")?;
    lab.stopped()?;
    global_tools::click(&mut lab.ui, &lab.root, "Keyboard")?;
    lab.latch()?;
    lab.click("detach-keyboard")?;
    lab.stopped()?;
    use pert_ui::{PresentationAction, PresentationStatus};
    let mut window = None;
    for request in lab.ui.take_presentation_requests()? {
        if let PresentationAction::Detach { view, options } = request.action() {
            let prepared = lab.ui.prepare_detach(view, options.clone())?;
            let detached = lab.ui.commit_detach(prepared)?;
            request.complete(PresentationStatus::Presented(detached.clone()))?;
            window = Some(detached);
        }
    }
    let window = window.ok_or("no detached keyboard")?;
    lab.ui.select_window(&window)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.latch()?;
    if close {
        assert!(matches!(
            lab.ui.close_detached_window()?,
            PresentationStatus::Closed
        ));
    } else {
        lab.ui.redock(&window)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    lab.stopped()
}

#[test]
fn document_change_and_replacement_retire_the_voice() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    // Quantum-rate envelope release now updates live without retiring the held voice.
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(
            revision.expected(),
            perty_project::identity::NodeId::try_from(44)?,
            "/release",
            "0.1",
        )
        .map_err(app_error)?;
    }
    lab.wait("release 0.1 applied")?;
    assert!(lab.session.audition.held().is_some());
    // Structural edits (like changing oscillator waveform) still retire the voice.
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(
            revision.expected(),
            perty_project::identity::NodeId::try_from(42)?,
            "/waveform",
            "\"Square\"",
        )
        .map_err(app_error)?;
    }
    lab.stopped()?;
    lab.wait("Project changed")?;
    lab.latch()?;
    replace_document(&mut lab)?;
    lab.stopped()?;
    lab.wait("stopped")?;
    assert!(lab.commands.session()?.audition.held().is_none());
    assert!(lab.commands.session()?.audition.status().get()?.is_empty());
    Ok(())
}

#[test]
fn refused_patch_reports_the_missing_connection() -> TestResult {
    let mut lab = Lab::open(false)?;
    lab.click("keyboard-hold")?;
    lab.press()?;
    lab.up()?;
    lab.wait("Connect the oscillator")?;
    lab.stopped()
}

#[test]
fn removing_keys_without_a_mode_change_resets_the_footer() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let keys = lab
        .ui
        .find_descendant(&lab.root, "piano-keys")?
        .ok_or("keys")?;
    lab.ui.unmount(&keys)?;
    lab.wait("stopped")?;
    lab.stopped()
}

#[test]
fn switching_instruments_during_release_retires_the_old_plan() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.press()?;
    lab.wait("Rendering")?;
    lab.up()?;
    lab.wait("Released")?;
    let missing = perty_project::identity::InstrumentId::try_from(24)?;
    assert!(
        lab.session
            .audition
            .press(missing, perty_core::midi::MidiNote::new(69)?)?
    );
    lab.session.audition.pointer_up()?;
    lab.wait("Cannot preview")?;
    lab.latch()?;
    lab.click("audition-panic")?;
    lab.stopped()
}

#[test]
fn new_press_consumes_cancel_before_the_mailbox_wakes() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.latch()?;
    let controller = &lab.session.audition;
    let (id, note) = controller.held().ok_or("latch")?;
    controller.cancel_input();
    assert!(controller.press(id, note)?);
    assert!(!controller.hold().get()?);
    controller.pointer_up()?;
    lab.wait("Released")?;
    lab.stopped()
}

#[test]
fn unavailable_edit_stops_cleanly_and_next_press_rebuilds() -> TestResult {
    let candidate =
        serde_json::from_value(crate::audition_tests::spare_filters().map_err(app_error)?)?;
    let mut lab = Lab::mount(Song::of(candidate).map_err(app_error)?)?;
    lab.latch()?;
    lab.wait("filter IDs 55, 56")?;
    lab.cutoff("888")?;
    lab.wait("Cutoff 888 Hz applied")?;
    assert!(
        lab.session
            .audition
            .status()
            .get()?
            .contains("filter IDs 55, 56")
    );
    {
        let mut song = lab.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.write_field_json(
            revision.expected(),
            perty_project::identity::NodeId::try_from(55)?,
            "/cutoff",
            "1001",
        )
        .map_err(app_error)?;
    }
    lab.wait("Press again to rebuild")?;
    lab.stopped()?;
    lab.latch()?;
    lab.cutoff("784")?;
    lab.wait("Cutoff 784 Hz applied")
}

#[test]
fn retrigger_includes_the_edited_tail_without_a_cancellation_warning() -> TestResult {
    let mut lab = Lab::open(true)?;
    lab.press()?;
    lab.wait("Rendering")?;
    let (id, note) = lab.session.audition.held().ok_or("note")?;
    lab.up()?;
    lab.wait("Released")?;
    lab.cutoff("732")?;
    assert!(lab.session.audition.press(id, note)?);
    lab.wait("Rendering")?;
    assert!(!lab.session.audition.status().get()?.contains("cancelled"));
    lab.session.audition.pointer_up()?;
    lab.wait("Released")
}

#[test]
#[ignore = "plays A4 on the selected output. Route to an isolated sink first"]
fn routed_keyboard_output() -> TestResult {
    let _guard = crate::app::playback::DEVICE_TEST.lock().unwrap();
    let candidate =
        serde_json::from_value(crate::audition_tests::spare_filters().map_err(app_error)?)?;
    let mut lab = Lab::mount(Song::of(candidate).map_err(app_error)?)?;
    lab.click("audio-status")?;
    assert!(lab.session.audition.audio().get()?);
    let start = Instant::now();
    lab.latch()?;
    eprintln!("First rendered block after {:?}", start.elapsed());
    std::thread::sleep(Duration::from_millis(650));
    let revision = lab.revision();
    let end = lab.drag_cutoff(65.)?;
    eprintln!("During drag: {}", lab.session.audition.status().get()?);
    std::thread::sleep(Duration::from_millis(650));
    assert_eq!(lab.revision(), revision);
    Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    lab.wait("Cutoff 8000 Hz restored")?;
    pointer(
        &mut lab.ui,
        end,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(lab.revision(), revision);
    std::thread::sleep(Duration::from_millis(550));
    lab.cutoff("800")?;
    lab.wait("Cutoff 800 Hz applied")?;
    std::thread::sleep(Duration::from_millis(650));
    lab.click("keyboard-hold")?;
    lab.wait("Released")?;
    std::thread::sleep(Duration::from_millis(400));
    lab.latch()?;
    std::thread::sleep(Duration::from_millis(250));
    lab.click("audition-panic")?;
    lab.stopped()?;
    std::thread::sleep(Duration::from_millis(250));
    lab.latch()?;
    std::thread::sleep(Duration::from_millis(250));
    lab.click("audio-status")?;
    lab.stopped()?;
    assert!(!lab.session.audition.audio().get()?);
    std::thread::sleep(Duration::from_millis(250));
    Ok(())
}
