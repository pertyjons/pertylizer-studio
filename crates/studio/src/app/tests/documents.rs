use super::*;

#[test]
fn missing_preview_reports_the_window_title() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(640., 480., 1.)?)?;
    use workspace::{Editor, Navigation};
    let owner = Rc::new(std::cell::RefCell::new(
        crate::song::Song::connection_lab().map_err(crate::document::app_error)?,
    ));
    let nav = Navigation::new(&ui, &owner, crate::icons::Icons::register(&ui)?)?;
    let missing = Editor::Preview(preview::Workspace::Analyze);
    let root = ui.mount_tree(Button::new("Try", nav.open(missing)).key("try"))?;
    nav.root.replace(Some(root.clone()));
    nav.visit(missing)?;
    nav.visit(Editor::Patch)?;
    let entry = nav.history.back()?.ok_or("no previous entry")?;
    nav.show(&mut ui, *entry.value(), workspace::Visit::Replay)?;
    assert_eq!(
        nav.history.current().get()?.ok_or("current")?.value(),
        &Editor::Patch
    );
    nav.status.set(String::new())?;
    let mut driver = Driver::new(&mut ui);
    driver.settle()?;
    driver.click(&root)?;
    driver.settle()?;
    assert!(nav.status.get()?.contains("Analyze"));
    Ok(())
}

#[test]
fn preview_links_keep_global_tools_and_return_to_the_pattern() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    let keys = ui.find_descendant(&root, "piano-keys")?.ok_or("keys")?;
    let initial = ui.bounds(&keys)?;
    let focus = global_tools::stripe(&ui, &root)?;
    ui.focus(&focus)?;
    let mut driver = Driver::new(&mut ui);
    driver.settle()?;
    for key in [
        KeyCode::F10,
        KeyCode::ArrowRight,
        KeyCode::ArrowRight,
        KeyCode::ArrowDown,
        KeyCode::Home,
        KeyCode::ArrowRight,
        KeyCode::Home,
        KeyCode::Enter,
    ] {
        driver.key(key)?;
    }
    Driver::new(&mut ui).settle()?;
    let visible = |ui: &Runtime, key: &str| {
        ui.inspect()
            .components
            .iter()
            .any(|c| c.visible && c.key == key)
    };
    assert!(visible(&ui, "embedded-roll") && visible(&ui, "timeline"));
    let mut current = "arrangement";
    for (next, link) in [
        ("piano-roll", "related-object"),
        ("note-grid", "related-object"),
        ("piano-roll", "related-object"),
        ("mod-grid", "open-mod-grid"),
        ("mixer", "related-object"),
        ("analyze", "open-analyze"),
        ("samples", "open-samples"),
        ("analyze", "open-analyze"),
    ] {
        let tab = ui.find(&tabs, &[current])?.ok_or("source")?;
        let button = ui.find_descendant(&tab, link)?.ok_or("destination")?;
        unfold(&mut ui, &button)?;
        Driver::new(&mut ui).click(&button)?;
        Driver::new(&mut ui).settle()?;
        assert!(visible(&ui, next), "{next}");
        assert_eq!(ui.bounds(&keys)?, initial);
        current = next;
    }
    let toggle = ui.find_descendant(&root, "compare")?.ok_or("compare")?;
    Driver::new(&mut ui).click(&toggle)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&toggle)?.value,
        Some(pert_ui::SemanticValue::Bool(false))
    );
    let mut driver = Driver::new(&mut ui);
    for key in [
        KeyCode::F10,
        KeyCode::End,
        KeyCode::ArrowDown,
        KeyCode::Home,
        KeyCode::ArrowRight,
    ] {
        driver.key(key)?;
    }
    assert!(visible(&ui, "submenu/patch-help"));
    Driver::new(&mut ui).key(KeyCode::Enter)?;
    assert!(visible(&ui, "patch"));
    Ok(())
}

#[test]
fn replacement_switches_commands_only_after_the_original_closes() -> TestResult {
    use crate::song::Song;
    use std::cell::RefCell;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let owner = Rc::new(RefCell::new(
        Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?,
    ));
    let root = mount_with_commands(
        &mut ui,
        owner.clone(),
        None,
        None,
        "original".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let pin = ui.find_descendant(&root, "pin-instrument")?.ok_or("pin")?;
    Driver::new(&mut ui).click(&pin)?;
    assert!(commands.session()?.instruments.pin().get()?.is_some());
    let stale = owner
        .borrow()
        .core
        .close_intent()
        .map_err(|e| e as Box<dyn std::error::Error>)?;
    {
        let mut song = owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        let (_, node, _) = song
            .parameter_nodes()
            .map_err(|e| e as Box<dyn std::error::Error>)?
            .into_iter()
            .find(|(_, _, kind)| kind == "envelope")
            .ok_or("envelope")?;
        song.write_field_json(revision.expected(), node, "/attack", "1.25")
            .map_err(|e| e as Box<dyn std::error::Error>)?;
    }
    let replace = |ui: &mut Runtime, close| {
        let next = Song::connection_lab().map_err(crate::document::app_error)?;
        mount_with_commands(
            ui,
            Rc::new(RefCell::new(next)),
            None,
            None,
            "replacement".into(),
            commands.clone(),
            Some((&root, close)),
        )
    };
    assert!(replace(&mut ui, stale).is_err());
    let show_analyze = |ui: &mut Runtime, root: &WidgetId| -> TestResult {
        let focus = global_tools::stripe(ui, root)?;
        ui.focus(&focus)?;
        let mut driver = Driver::new(ui);
        driver.chord(pert_ui::KeyChord::primary('p').shifted(), KeyCode::KeyP)?;
        driver.type_text("Analyze")?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        let tabs = ui.find_descendant(root, "views")?.ok_or("views")?;
        let analyze = ui.find(&tabs, &["analyze"])?.ok_or("analyze")?;
        assert!(ui.bounds(&analyze)?.is_some());
        Ok(())
    };
    Driver::new(&mut ui).settle()?;
    assert!(commands.session()?.instruments.pin().get()?.is_some());
    show_analyze(&mut ui, &root)?;
    assert!(commands.session()?.nav.history.state().get()?.can_go_back());
    let close = owner
        .borrow()
        .core
        .close_intent()
        .map_err(|e| e as Box<dyn std::error::Error>)?;
    global_tools::click(&mut ui, &root, "Keyboard")?;
    let panels = layout::capture(&ui, &root).map_err(crate::document::app_error)?;
    let next = replace(&mut ui, close)?;
    Driver::new(&mut ui).settle()?;
    assert!(ui.children(&root).is_err());
    assert!(commands.session()?.instruments.pin().get()?.is_none());
    assert!(!commands.session()?.nav.history.state().get()?.can_go_back());
    assert_eq!(
        layout::capture(&ui, &next).map_err(crate::document::app_error)?,
        panels
    );
    let visible = |ui: &Runtime| {
        ui.inspect()
            .components
            .iter()
            .any(|c| c.key == "piano-keys" && c.visible)
    };
    assert!(!visible(&ui));
    let indicator = global_tools::stripe(&ui, &next)?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&indicator)?.items[0].expanded,
        Some(false)
    );
    for expected in [true, false] {
        global_tools::click(&mut ui, &next, "Keyboard")?;
        assert_eq!(visible(&ui), expected);
    }
    commands
        .session()?
        .nav
        .defaults
        .reset(&mut ui, &next)
        .map_err(crate::document::app_error)?;
    Driver::new(&mut ui).settle()?;
    assert!(visible(&ui));
    assert_eq!(
        Driver::new(&mut ui).semantics(&indicator)?.items[0].expanded,
        Some(true)
    );
    show_analyze(&mut ui, &next)?;
    Ok(())
}

#[test]
fn registered_editors_match_the_mounted_document() -> TestResult {
    use workspace::Editor;
    let mut keys = std::collections::BTreeSet::new();
    for editor in Editor::all() {
        let (key, title) = editor.destination();
        assert!(keys.insert(key), "{key}");
        assert!(!title.is_empty());
    }
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    for editor in Editor::all() {
        let key = editor.destination().0;
        assert!(ui.find(&tabs, &[key])?.is_some(), "{key}");
    }
    Ok(())
}

#[test]
fn command_palette_and_navigation_history_restore_editors() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let owner = Rc::new(std::cell::RefCell::new(
        crate::song::Song::connection_lab().map_err(crate::document::app_error)?,
    ));
    let root = mount_with_commands(
        &mut ui,
        owner.clone(),
        None,
        None,
        "history".into(),
        commands,
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let state = || -> Result<_, RuntimeError> {
        let song = owner.borrow();
        Ok((
            song.core.snapshot().revision(),
            song.core
                .history_position()
                .map_err(crate::document::app_error)?,
        ))
    };
    let before = state()?;
    let focus = global_tools::stripe(&ui, &root)?;
    ui.focus(&focus)?;
    let mut driver = Driver::new(&mut ui);
    driver.chord(pert_ui::KeyChord::primary('p').shifted(), KeyCode::KeyP)?;
    driver.type_text("Analyze")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    let visible = |ui: &Runtime, key: &str| {
        ui.inspect()
            .components
            .iter()
            .any(|c| c.visible && c.key == key)
    };
    assert!(visible(&ui, "analyze"));
    let nav = ui
        .find_descendant(&root, "navigator")?
        .ok_or("navigation")?;
    for (action, view) in [("back", "patch"), ("forward", "analyze")] {
        let button = ui.find_descendant(&nav, action)?.ok_or("button")?;
        let mut driver = Driver::new(&mut ui);
        driver.click(&button)?;
        driver.settle()?;
        assert!(visible(&ui, view), "{view}");
        assert_eq!(state()?, before);
    }
    Ok(())
}

#[test]
fn settings_window_survives_replacement_and_stays_out_of_layout_recovery() -> TestResult {
    use pert_ui::{KeyChord, PresentationAction, PresentationStatus};
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let owner = || {
        crate::song::Song::connection_lab()
            .map(|song| Rc::new(std::cell::RefCell::new(song)))
            .map_err(crate::document::app_error)
    };
    let initial = owner()?;
    let root = mount_with_commands(
        &mut ui,
        initial.clone(),
        None,
        None,
        "original".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let open = |ui: &mut Runtime| Driver::new(ui).chord(KeyChord::primary(','), KeyCode::Comma);
    open(&mut ui)?;
    let request = ui
        .take_presentation_requests()?
        .pop()
        .ok_or("preferences")?;
    let PresentationAction::Detach { view, options } = request.action() else {
        return Err("detach".into());
    };
    let view = view.clone();
    let prepared = ui.prepare_detach(&view, options.clone())?;
    let id = ui.commit_detach(prepared)?;
    request.complete(PresentationStatus::Presented(id.clone()))?;
    ui.select_window(&id)?;
    ui.set_viewport(Viewport::new(620., 420., 1.)?)?;
    Driver::new(&mut ui).settle()?;
    let click = |ui: &mut Runtime, key: &str| -> TestResult {
        let target = ui
            .find_descendant(&view, key)?
            .ok_or_else(|| format!("Missing {key}"))?;
        Driver::new(ui).click(&target)?;
        Ok(())
    };
    click(&mut ui, "in")?;
    click(&mut ui, "show-audio")?;
    click(&mut ui, "stay")?;
    click(&mut ui, "show-audio")?;
    click(&mut ui, "discard")?;
    for (width, height) in [(900., 600.), (1280., 820.)] {
        for zoom in [1., 1.25] {
            ui.ui_settings().set_zoom(pert_ui::UiZoom::new(zoom)?)?;
            ui.set_viewport(Viewport::new(width, height, 1.)?)?;
            Driver::new(&mut ui).settle()?;
            assert!(
                ui.find_descendant(&view, "device")?
                    .ok_or("device")?
                    .is_visible()
            );
            assert!(
                ui.validation_report().issues.is_empty(),
                "{:?}",
                ui.validation_report().issues
            );
        }
    }
    ui.ui_settings().set_zoom(pert_ui::UiZoom::default())?;
    click(&mut ui, "show-appearance")?;
    ui.set_viewport(Viewport::new(620., 420., 1.)?)?;
    Driver::new(&mut ui).settle()?;
    let zoom = ui.find_descendant(&view, "in")?.ok_or("zoom")?;
    let before = ui.ui_settings().zoom()?;
    Driver::new(&mut ui).click(&zoom)?;
    assert_eq!(ui.ui_settings().zoom()?, before);
    let apply = ui.find_descendant(&view, "apply")?.ok_or("Apply")?;
    Driver::new(&mut ui).click(&apply)?;
    assert_eq!(ui.ui_settings().zoom()?, before.increased());
    ui.select_window(&ui.primary_window())?;
    let close = initial
        .borrow()
        .core
        .close_intent()
        .map_err(crate::document::app_error)?;
    mount_with_commands(
        &mut ui,
        owner()?,
        None,
        None,
        "replacement".into(),
        commands.clone(),
        Some((&root, close)),
    )?;
    Driver::new(&mut ui).settle()?;
    commands
        .session()?
        .nav
        .recover_windows(&ui, commands.preferences.window_id())?;
    assert!(!ui.has_presentation_requests());
    open(&mut ui)?;
    let request = ui.take_presentation_requests()?.pop().ok_or("reuse")?;
    assert!(matches!(request.action(),PresentationAction::Activate(window) if window==&id));
    request.complete(PresentationStatus::ActivationRequested(id.clone()))?;
    ui.select_window(&id)?;
    Driver::new(&mut ui).key(KeyCode::Escape)?;
    let request = ui.take_presentation_requests()?.pop().ok_or("close")?;
    assert!(matches!(request.action(),PresentationAction::Close(window) if window==&id));
    commands.preferences.closing(&mut ui, &id);
    assert_eq!(commands.preferences.window_id(), None);
    let focus = ui
        .take_presentation_requests()?
        .pop()
        .ok_or("restore editor focus")?;
    let primary = ui.primary_window();
    assert!(matches!(focus.action(),PresentationAction::Activate(window) if window==&primary));
    focus.complete(PresentationStatus::ActivationRequested(primary))?;
    request.complete(ui.close_detached_window()?)?;
    assert!(!ui.contains_window(&id));
    assert!(ui.children(&view).is_err());
    Ok(())
}
