use super::*;
use pert_ui::{PresentationAction, PresentationStatus};

#[test]
fn fresh_menu() -> TestResult {
    for command in [true, false] {
        let mut ui = crate::test_runtime();
        lab(&mut ui)?;
        assert!(ui.focused().is_none());
        for (code, key) in [(KeyCode::F10, "title/file"), (KeyCode::ArrowDown, "items")] {
            if command {
                Driver::new(&mut ui).key(code)?;
            } else {
                for action in [KeyAction::Press, KeyAction::Release] {
                    ui.key_input(code, action)?;
                }
            }
            Driver::new(&mut ui).settle()?;
            assert_eq!(ui.key(&ui.focused().ok_or("no menu focus")?)?, key);
        }
    }
    Ok(())
}

#[test]
fn hidden_owner_close() -> TestResult {
    for global in [false, true] {
        let mut ui = crate::test_runtime();
        let root = lab(&mut ui)?;
        let find = |ui: &Runtime, key: &str| {
            ui.find_descendant(&root, key)?
                .ok_or(RuntimeError::Unmounted)
        };
        let body = find(&ui, if global { "piano-keys" } else { "module-tree" })?;
        if global {
            let button = find(&ui, "detach-keyboard")?;
            Driver::new(&mut ui).click(&button)?;
        } else {
            let patch = find(&ui, "patch-view")?;
            let panel = ui.find_descendant(&patch, "modules")?.ok_or("modules")?;
            let options = ui.find_descendant(&panel, "options")?.ok_or("options")?;
            ui.focus(
                &ui.find_descendant(&options, "button")?
                    .ok_or("options button")?,
            )?;
            let mut driver = Driver::new(&mut ui);
            driver.settle()?;
            driver.key(KeyCode::Enter)?;
            let menu = ui.focused().ok_or("menu")?;
            let mut driver = Driver::new(&mut ui);
            let steps = driver
                .semantics(&menu)?
                .items
                .iter()
                .filter(|item| !item.disabled)
                .position(|item| item.name.as_deref() == Some("Open in window"))
                .ok_or("detach action")?;
            for _ in 0..steps {
                driver.key(KeyCode::ArrowDown)?;
            }
            driver.key(KeyCode::Enter)?;
        }
        Driver::new(&mut ui).settle()?;
        let primary = ui.primary_window();
        for request in ui.take_presentation_requests()? {
            if let PresentationAction::Detach { view, options } = request.action() {
                let prepared = ui.prepare_detach(view, options.clone())?;
                let window = ui.commit_detach(prepared)?;
                request.complete(PresentationStatus::Presented(window))?;
            }
        }
        ui.select_window(&primary)?;
        Driver::new(&mut ui).settle()?;
        let window = ui.window_of(&body)?;
        assert_ne!(window, primary);
        let tabs = find(&ui, "views")?;
        if global {
            ui.set_window_visible(false)?;
        } else {
            ui.reveal_child(&tabs, "mixer")?;
            ui.focus(&global_tools::stripe(&ui, &root)?)?;
        }
        Driver::new(&mut ui).settle()?;
        let before = ui.focused();
        ui.select_window(&window)?;
        assert_eq!(ui.close_detached_window()?, PresentationStatus::Closed);
        assert!(!ui.contains_window(&window));
        assert_eq!(ui.focused(), before);
        if global {
            ui.set_window_visible(true)?;
        } else {
            assert!(
                !ui.inspect()
                    .components
                    .iter()
                    .any(|c| c.key == "patch-view" && c.visible)
            );
            ui.reveal_child(&tabs, "patch")?;
        }
        Driver::new(&mut ui).settle()?;
        if global {
            global_tools::click(&mut ui, &root, "Keyboard")?;
        } else {
            let restore = find(&ui, "toggle-patch-panels")?;
            Driver::new(&mut ui).click(&restore)?;
        }
        Driver::new(&mut ui).settle()?;
        assert_eq!(ui.window_of(&body)?, primary);
        assert!(
            ui.inspect()
                .components
                .iter()
                .any(|c| c.key == if global { "piano-keys" } else { "module-tree" } && c.visible)
        );
    }
    Ok(())
}
