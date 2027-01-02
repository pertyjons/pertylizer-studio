use super::*;

#[test]
fn the_position_counts_from_one() {
    let shown = |tick| bar_and_beat(&SongBars::default(), SongTick::new(tick));
    assert_eq!([0, 7 * 960].map(shown), ["001:01", "002:04"]);
}

#[test]
fn a_typed_tempo_is_saved_and_follows_undo() -> Result<(), Box<dyn std::error::Error>> {
    use pert_ui::{KeyAction, KeyCode, TextCommand, testing::Driver};
    let mut ui = crate::test_runtime();
    ui.set_viewport(pert_ui::Viewport::new(1280., 820., 1.)?)?;
    let commands = Commands::new(&mut ui)?;
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let owner = std::rc::Rc::new(std::cell::RefCell::new(song));
    let root = super::super::mount_with_commands(
        &mut ui,
        owner.clone(),
        None,
        None,
        "tempo-test".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let session = commands.session()?;
    let saved = || {
        let snapshot = owner.borrow().core.snapshot();
        snapshot.document().data().transport.start_tempo().as_f64()
    };
    let before = saved();
    let field = ui.find_descendant(&root, "bpm")?.ok_or("bpm")?;
    ui.text_command(&field, TextCommand::BeginEdit)?;
    Driver::new(&mut ui).settle()?;
    ui.text_command(&field, TextCommand::SelectAll)?;
    ui.text_input("133.5")?;
    ui.key_input(KeyCode::Enter, KeyAction::Press)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!((saved(), session.tempo.get()?), (133.5, 133.5));

    let revision = owner.borrow().core.snapshot().revision().expected();
    owner
        .borrow_mut()
        .core
        .change_history(
            revision,
            perty_project::authoring::operations::HistoryDirection::Undo,
        )
        .map_err(crate::document::app_error)?;
    assert_eq!((saved(), session.tempo.get()?), (before, before));
    Ok(())
}
