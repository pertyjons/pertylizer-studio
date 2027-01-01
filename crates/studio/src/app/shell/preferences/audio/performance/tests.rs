use super::*;
use crate::app::{commands::Commands, mount_with_commands, playback::calibration::Report};
use pert_ui::testing::Driver;

#[test]
fn calibration_only_edits_the_draft_on_explicit_selection() -> Result<(), Box<dyn std::error::Error>>
{
    let (mut ui, prefs, page, root) = setup()?;
    let button = ui.find_descendant(&root, "recommend")?.unwrap();
    let output = Output {
        rate: Rate::Hz48000,
        period: Period::Frames128,
        ..Output::default()
    };
    page.report.set(Some(Report {
        recommendation: Some(output),
        details: "Test measurement".into(),
    }))?;
    Driver::new(&mut ui).settle()?;
    assert!(!page.dirty(&prefs)?);
    Driver::new(&mut ui).click(&button)?;
    assert_eq!(page.request.get()?, output);
    assert!(page.dirty(&prefs)?);
    assert_eq!(
        prefs.audio.storage.borrow().applied,
        Some(Output::default())
    );
    Driver::new(&mut ui).key(KeyCode::Escape)?;
    Driver::new(&mut ui).settle()?;
    assert!(prefs.settings_root().is_none());
    assert_eq!(
        prefs.audio.storage.borrow().applied,
        Some(Output::default())
    );
    Ok(())
}

type Fixture = (Runtime, Rc<Preferences>, Rc<Page>, WidgetId);

fn setup() -> Result<Fixture, Box<dyn std::error::Error>> {
    setup_with(None)
}

fn setup_with(file: Option<PathBuf>) -> Result<Fixture, Box<dyn std::error::Error>> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(pert_ui::Viewport::new(900., 600., 1.)?)?;
    let commands = Commands::new(&mut ui)?;
    let prefs = commands.preferences.clone();
    let (storage, _) = crate::app::playback::settings::Storage::load(file);
    prefs.audio.storage.replace(storage);
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let _root = mount_with_commands(
        &mut ui,
        Rc::new(RefCell::new(song)),
        None,
        None,
        "studio".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    prefs.open_window(&mut ui, move || commands.session())?;
    prefs.navigate(&mut ui, true)?;
    Driver::new(&mut ui).settle()?;
    prefs.audio.enabled.set(true)?;
    let page = prefs.window.borrow().as_ref().unwrap().audio.clone();
    // No test reads the devices of this computer.
    page.scanned.set(true);
    let root = prefs.settings_root().unwrap();
    Ok((ui, prefs, page, root))
}

#[test]
fn progress_blocks_escape_and_waits_for_worker_after_stop() -> Result<(), Box<dyn std::error::Error>>
{
    let (mut ui, prefs, page, root) = setup()?;
    for stop in [true, false] {
        prefs.audio.working.set(true)?;
        page.start_progress()?;
        Driver::new(&mut ui).settle()?;
        Driver::new(&mut ui).key(KeyCode::Escape)?;
        let button = ui.find_descendant(&root, "stop-calibration")?.unwrap();
        if stop {
            Driver::new(&mut ui).click(&button)?;
            assert!(page.stopping.get()?);
        }
        Driver::new(&mut ui).advance(std::time::Duration::from_millis(300))?;
        assert_eq!(page.progress.status().get()?, pert_ui::DialogStatus::Open);
        prefs.audio.working.set(false)?;
        Driver::new(&mut ui).advance(std::time::Duration::from_millis(300))?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(page.progress.status().get()?, pert_ui::DialogStatus::Idle);
        assert!(prefs.settings_open());
    }
    Ok(())
}

#[test]
fn fast_failure_releases_progress_before_the_first_timer() -> Result<(), Box<dyn std::error::Error>>
{
    let (mut ui, prefs, page, _root) = setup()?;
    prefs.audio.working.set(true)?;
    page.start_progress()?;
    prefs.audio.working.set(false)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(page.progress.status().get()?, pert_ui::DialogStatus::Idle);
    assert!(prefs.settings_open());
    Ok(())
}

#[test]
fn audio_tab_waits_for_output_and_preserves_a_dirty_request()
-> Result<(), Box<dyn std::error::Error>> {
    let (mut ui, prefs, page, root) = setup()?;
    let tabs = ui.find_descendant(&root, "settings-tabs")?.unwrap();
    let device = ui.find_descendant(&root, "device")?.unwrap();
    prefs.audio.working.set(true)?;
    ui.focus(&tabs)?;
    Driver::new(&mut ui).key(KeyCode::ArrowLeft)?;
    assert!(device.is_visible());
    assert!(page.pending.get()?.is_none());
    assert!(
        prefs
            .audio
            .message
            .get()?
            .starts_with("Stop the audio operation")
    );
    prefs.audio.working.set(false)?;
    page.request.set(Output {
        period: Period::Frames128,
        ..Output::default()
    })?;
    prefs.navigate(&mut ui, false)?;
    Driver::new(&mut ui).settle()?;
    assert!(device.is_visible());
    assert!(page.dirty(&prefs)?);
    let discard = ui.find_descendant(&root, "discard")?.unwrap();
    Driver::new(&mut ui).click(&discard)?;
    assert!(!device.is_visible());
    assert!(!page.dirty(&prefs)?);
    assert!(ui.find_descendant(&root, "in")?.unwrap().is_visible());
    Ok(())
}

fn shown(ui: &Runtime, root: &WidgetId, key: &str) -> Result<bool, RuntimeError> {
    Ok(ui
        .find_descendant(root, key)?
        .is_some_and(|id| id.is_visible()))
}

#[test]
fn a_list_marks_what_the_device_lacks_and_apply_waits_for_a_change()
-> Result<(), Box<dyn std::error::Error>> {
    let (mut ui, prefs, page, root) = setup()?;
    prefs.audio.choices.set(Some(vec![Output::default()]))?;
    Driver::new(&mut ui).settle()?;
    let enabled = |ui: &mut Runtime, key: &str| -> Result<bool, Box<dyn std::error::Error>> {
        let id = ui.find_descendant(&root, key)?.ok_or("button")?;
        Ok(!Driver::new(ui).semantics(&id)?.disabled)
    };
    assert!(!enabled(&mut ui, "apply-audio")?);
    assert!(!shown(&ui, &root, "availability")?);

    let rate = ui.find_descendant(&root, "rate")?.ok_or("rate")?;
    let rate = Driver::new(&mut ui).exposed_part(&rate, "control")?;
    ui.focus(&rate)?;
    let mut driver = Driver::new(&mut ui);
    for key in [
        KeyCode::Enter,
        KeyCode::ArrowDown,
        KeyCode::ArrowDown,
        KeyCode::Enter,
    ] {
        driver.key(key)?;
        driver.settle()?;
    }
    assert_eq!(page.request.get()?.rate, Rate::Hz44100);
    assert!(enabled(&mut ui, "apply-audio")?);
    assert!(shown(&ui, &root, "availability")?);
    let value = Driver::new(&mut ui).semantics(&rate)?.value;
    assert!(format!("{value:?}").contains("44100 Hz (unavailable)"));
    Ok(())
}

#[test]
fn recovery_shows_only_while_the_settings_need_it() -> Result<(), Box<dyn std::error::Error>> {
    let (mut ui, prefs, page, root) = setup()?;
    let keys = ["session", "retry-read", "replace"];
    for key in keys {
        assert!(!shown(&ui, &root, key)?, "{key}");
    }
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("audio.json");
    std::fs::write(&file, "{}")?;
    let (storage, warning) = crate::app::playback::settings::Storage::load(Some(file));
    assert!(warning.is_some());
    prefs.audio.storage.replace(storage);
    page.follow(&prefs)?;
    Driver::new(&mut ui).settle()?;
    for key in keys {
        assert!(shown(&ui, &root, key)?, "{key}");
    }
    Ok(())
}

#[test]
fn a_choice_for_the_session_is_not_called_saved_and_can_still_be_applied()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let (mut ui, prefs, page, root) = setup_with(Some(dir.path().join("audio.json")))?;
    let output = Output {
        rate: Rate::Hz48000,
        ..Output::default()
    };
    let look = |ui: &mut Runtime| -> Result<_, Box<dyn std::error::Error>> {
        page.follow(&prefs)?;
        Driver::new(ui).settle()?;
        let text = ui.find_descendant(&root, "applied")?.ok_or("applied")?;
        let apply = ui.find_descendant(&root, "apply-audio")?.ok_or("apply")?;
        let driver = Driver::new(ui);
        let text = driver.semantics(&text)?;
        Ok((
            format!("{:?} {:?}", text.name, text.value).contains("Saved: "),
            !driver.semantics(&apply)?.disabled,
        ))
    };
    assert_eq!(look(&mut ui)?, (true, false));
    prefs.audio.storage.borrow_mut().use_for_session(output);
    page.request.set(output)?;
    assert_eq!(look(&mut ui)?, (false, true));
    assert!(shown(&ui, &root, "session")?);
    assert!(!shown(&ui, &root, "replace")?);
    prefs.audio.storage.borrow_mut().save(output, false)?;
    assert_eq!(look(&mut ui)?, (true, false));
    assert!(!shown(&ui, &root, "session")?);
    Ok(())
}
