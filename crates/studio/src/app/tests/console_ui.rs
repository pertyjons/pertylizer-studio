use super::*;
use pert_ui::{Clipboard, ClipboardError, KeyChord, KeyCode};

#[derive(Default)]
struct Memory(String);

impl Clipboard for Memory {
    fn read_text(&mut self) -> Result<String, ClipboardError> {
        Ok(self.0.clone())
    }
    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        text.clone_into(&mut self.0);
        Ok(())
    }
}

#[test]
fn console_selects_copies_and_collects_hidden_or_paused_output() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_clipboard(Memory::default())?;
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    // No placements, so each Play emits a synchronous diagnostic.
    let song = crate::song::Song::phrase_lab().map_err(crate::document::app_error)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let click = |ui: &mut Runtime, key: &str| -> TestResult {
        let id = ui.find_descendant(&root, key)?.ok_or("missing control")?;
        let mut driver = Driver::new(ui);
        driver.click(&id)?;
        driver.settle()?;
        Ok(())
    };
    global_tools::click(&mut ui, &root, "Console")?;
    let text = ui.find_descendant(&root, "console-text")?.ok_or("text")?;
    let bounds = ui.bounds(&text)?.ok_or("text bounds")?;
    let start = Point::new(bounds.x() + 1., bounds.y() + 6.)?;
    let mut driver = Driver::new(&mut ui);
    driver.drag(start, start.offset(64., 0.)?)?;
    driver.chord(KeyChord::primary('c'), KeyCode::KeyC)?;
    driver.settle()?;
    let part = ui.clipboard_text()?;
    assert!(part.contains(':'), "{part:?}");
    let mut driver = Driver::new(&mut ui);
    driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.chord(KeyChord::primary('c'), KeyCode::KeyC)?;
    driver.settle()?;
    let original = ui.clipboard_text()?;
    assert!(original.contains(" UTC [Project]"));
    assert!(original.starts_with(&part) && original.len() > part.len());
    click(&mut ui, "pause-console")?;
    click(&mut ui, "play")?;
    click(&mut ui, "copy-console")?;
    assert_eq!(ui.clipboard_text()?, original);
    click(&mut ui, "pause-console")?;
    click(&mut ui, "copy-console")?;
    assert!(ui.clipboard_text()?.contains("[Audio]"));
    click(&mut ui, "clear-console")?;
    global_tools::click(&mut ui, &root, "Console")?;
    click(&mut ui, "play")?;
    global_tools::click(&mut ui, &root, "Console")?;
    click(&mut ui, "copy-console")?;
    let latest = ui.clipboard_text()?;
    assert!(
        latest.contains("[Audio]") && !latest.contains("[Project]"),
        "{latest:?}"
    );
    Ok(())
}

#[test]
fn footer_error_supports_partial_and_full_copy_when_clipped() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_clipboard(Memory::default())?;
    ui.set_viewport(Viewport::new(640., 480., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let owner = Rc::new(std::cell::RefCell::new(
        crate::song::Song::connection_lab().map_err(crate::document::app_error)?,
    ));
    let root = mount_with_commands(
        &mut ui,
        owner.clone(),
        None,
        None,
        "studio".into(),
        commands,
        None,
    )?;
    let error = format!(
        "Export failed · {} — end of message",
        "long path/".repeat(24)
    );
    owner.borrow().core.report_status(error.clone());
    Driver::new(&mut ui).settle()?;
    let footer = ui.find_descendant(&root, "status-bar")?.ok_or("footer")?;
    let status = ui.find_descendant(&footer, "status")?.ok_or("status")?;
    let bounds = ui.bounds(&status)?.ok_or("status bounds")?;
    let start = Point::new(bounds.x() + 1., bounds.y() + 6.)?;
    let mut driver = Driver::new(&mut ui);
    driver.drag(start, start.offset(60., 0.)?)?;
    driver.chord(KeyChord::primary('c'), KeyCode::KeyC)?;
    driver.settle()?;
    let part = ui.clipboard_text()?;
    assert!(
        part.starts_with("Export") && part.len() < error.len(),
        "{part:?}"
    );
    let mut driver = Driver::new(&mut ui);
    driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.chord(KeyChord::primary('c'), KeyCode::KeyC)?;
    driver.settle()?;
    assert_eq!(ui.clipboard_text()?, error);
    Ok(())
}

#[test]
fn panel_actions_show_their_current_names_on_hover() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let hover =
        |ui: &mut Runtime, key: &str, name: &str| -> Result<WidgetId, Box<dyn std::error::Error>> {
            let help = ui
                .find_descendant(&root, &format!("{key}-help"))?
                .ok_or("tooltip")?;
            let button = ui.find_descendant(&help, key)?.ok_or("action")?;
            let center = ui.bounds(&button)?.ok_or("action bounds")?.center();
            let driver = Driver::new(ui);
            assert_eq!(driver.semantics(&button)?.name.as_deref(), Some(name));
            pointer(ui, center, PointerKind::Move)?;
            let mut driver = Driver::new(ui);
            driver.settle()?;
            driver.advance(std::time::Duration::from_millis(550))?;
            assert_eq!(driver.semantics(&help)?.expanded, Some(true), "{key}");
            Ok(button)
        };
    hover(&mut ui, "clear-history", "Clear note history")?;
    global_tools::click(&mut ui, &root, "Console")?;
    let pause = hover(&mut ui, "pause-console", "Pause console output")?;
    Driver::new(&mut ui).click(&pause)?;
    Driver::new(&mut ui).settle()?;
    hover(&mut ui, "copy-console", "Copy all console text")?;
    hover(&mut ui, "clear-console", "Clear console")?;
    hover(&mut ui, "pause-console", "Resume console output")?;
    Ok(())
}

#[test]
fn activity_filters_hidden_playback_errors_and_resets() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_clipboard(Memory::default())?;
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let song = crate::song::Song::phrase_lab().map_err(crate::document::app_error)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let click = |ui: &mut Runtime, key: &str| -> TestResult {
        let id = ui
            .find_descendant(&root, key)?
            .ok_or_else(|| format!("Missing {key}"))?;
        let mut driver = Driver::new(ui);
        driver.click(&id)?;
        driver.settle()?;
        Ok(())
    };
    click(&mut ui, "play")?;
    global_tools::click(&mut ui, &root, "Console")?;
    click(&mut ui, "toggle-activity")?;
    click(&mut ui, "copy-console")?;
    let all = ui.clipboard_text()?;
    assert!(
        all.contains("[Error] [Audio]") && all.contains("[Info] [Project]"),
        "{all}"
    );
    click(&mut ui, "activity-search")?;
    let mut driver = Driver::new(&mut ui);
    driver.type_text("audio")?;
    driver.settle()?;
    click(&mut ui, "copy-console")?;
    let filtered = ui.clipboard_text()?;
    assert!(
        filtered.contains("[Audio]") && !filtered.contains("[Project]"),
        "{filtered}"
    );
    click(&mut ui, "toggle-activity")?;
    click(&mut ui, "copy-console")?;
    let compact = ui.clipboard_text()?;
    assert!(compact.contains("[Project]") && !compact.contains("[Error]"));
    click(&mut ui, "toggle-activity")?;
    click(&mut ui, "copy-console")?;
    assert_eq!(ui.clipboard_text()?, filtered);
    click(&mut ui, "reset-activity")?;
    click(&mut ui, "copy-console")?;
    assert_eq!(ui.clipboard_text()?, all);
    click(&mut ui, "pause-console")?;
    click(&mut ui, "play")?;
    for (key, index) in [("activity-source", 2), ("activity-level", 3)] {
        let id = ui.find_descendant(&root, key)?.ok_or("missing filter")?;
        let mut driver = Driver::new(&mut ui);
        let trigger = driver.exposed_part(&id, "control")?;
        let items = driver.exposed_part(&id, "options")?;
        driver.click(&trigger)?;
        driver.click_item(&items, index)?;
        driver.settle()?;
    }
    click(&mut ui, "copy-console")?;
    assert_eq!(ui.clipboard_text()?, filtered);
    click(&mut ui, "pause-console")?;
    click(&mut ui, "copy-console")?;
    assert_eq!(ui.clipboard_text()?.matches("[Error] [Audio]").count(), 2);
    Ok(())
}
