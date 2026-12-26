use super::*;
use crate::app::{commands::Commands, mount_with_commands, playback::calibration::Report};
use pert_ui::testing::Driver;

#[test]
fn calibration_only_edits_the_draft_on_explicit_selection() -> Result<(), Box<dyn std::error::Error>>
{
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
