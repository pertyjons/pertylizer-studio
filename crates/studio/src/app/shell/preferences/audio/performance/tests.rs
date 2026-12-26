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
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(900., 600., 1.)?)?;
    let commands = Commands::new(&mut ui)?;
    let prefs = commands.preferences.clone();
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
    prefs.navigate(&ui, true, None)?;
    Driver::new(&mut ui).settle()?;
    prefs.audio.enabled.set(true)?;
    let page = prefs.window.borrow().as_ref().unwrap().audio.clone();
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
