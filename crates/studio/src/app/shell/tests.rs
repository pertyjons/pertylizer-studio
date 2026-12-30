use super::*;
use perty_project::transport::MeterChange;

#[test]
fn the_position_follows_the_meter() -> Result<(), Box<dyn std::error::Error>> {
    let meter = |beats: u16, unit: u16| -> Result<Meter, Box<dyn std::error::Error>> {
        Ok(Meter {
            numerator: beats.try_into()?,
            denominator: unit.try_into()?,
        })
    };
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let mut transport = song.core.snapshot().document().data().transport.clone();
    transport.default_meter = meter(3, 4)?;
    transport.meter_changes = vec![MeterChange {
        at: SongTick::new(6 * 960),
        meter: meter(6, 8)?,
    }];
    for (tick, shown) in [
        (0, "001:01"),
        (2 * 960, "001:03"),
        (3 * 960, "002:01"),
        (6 * 960, "003:01"),
        (6 * 960 + 480, "003:02"),
        (9 * 960, "004:01"),
    ] {
        assert_eq!(bar_and_beat(&transport, SongTick::new(tick)), shown);
    }
    transport.default_meter = meter(4, 4)?;
    transport.meter_changes.clear();
    assert_eq!(bar_and_beat(&transport, SongTick::new(7 * 960)), "002:04");
    Ok(())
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
