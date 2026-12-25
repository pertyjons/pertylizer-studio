use super::*;

#[test]
fn reopen_both_left_panels_from_the_stripe() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280.0, 820.0, 1.0)?)?;
    let root = mount(&mut ui)?;
    Driver::new(&mut ui).settle()?;
    let patch = ui.find_descendant(&root, "patch-view")?.ok_or("patch")?;
    let stripe = ui
        .find_descendant(&patch, "stripe-left")?
        .ok_or("left stripe")?;
    let visible = |ui: &Runtime, key: &str| {
        ui.inspect()
            .components
            .iter()
            .any(|c| c.key == key && c.visible)
    };
    for (top, instruments, modules) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
        (false, true, true),
    ] {
        let bounds = ui.bounds(&stripe)?.ok_or("stripe bounds")?;
        let point = Point::new(
            bounds.x() + 12.0,
            if top {
                bounds.y() + 12.0
            } else {
                bounds.y() + bounds.height() - 12.0
            },
        )?;
        Driver::new(&mut ui).click_at(point)?;
        assert_eq!(
            (visible(&ui, "instrument-tree"), visible(&ui, "module-tree")),
            (instruments, modules)
        );
    }
    for key in ["instruments", "modules"] {
        let panel = ui.find_descendant(&patch, key)?.ok_or("panel")?;
        let hide = ui.find_descendant(&panel, "hide")?.ok_or("hide button")?;
        Driver::new(&mut ui).click(&hide)?;
    }
    assert!(!visible(&ui, "instrument-tree") && !visible(&ui, "module-tree"));
    let restore = ui
        .find_descendant(&root, "toggle-patch-panels")?
        .ok_or("restore")?;
    Driver::new(&mut ui).click(&restore)?;
    assert!(visible(&ui, "instrument-tree") && visible(&ui, "module-tree"));
    Ok(())
}

#[test]
fn compact_patch_keeps_both_trees_interactive() -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(640., 480., 1.)?)?;
    let root = mount(&mut ui)?;
    Driver::new(&mut ui).settle()?;
    for key in ["instrument-tree", "module-tree", "status-bar"] {
        let id = ui.find_descendant(&root, key)?.ok_or("control")?;
        let r = ui.bounds(&id)?.ok_or("bounds")?;
        assert!(r.height() >= 12. && r.width() >= 12., "{key} {r:?}");
    }
    assert!(
        ui.validation_report().issues.is_empty(),
        "{:?}",
        ui.validation_report().issues
    );
    Ok(())
}

#[test]
fn global_tools_share_the_bottom_and_record_key_presses() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let find = |ui: &Runtime, key: &str| -> Result<WidgetId, Box<dyn std::error::Error>> {
        ui.find_descendant(&root, key)?
            .ok_or_else(|| format!("missing {key}").into())
    };
    let keys = find(&ui, "piano-keys")?;
    let plot = find(&ui, "note-plot")?;
    let left = ui.bounds(&keys)?.ok_or("keyboard bounds")?;
    let right = ui.bounds(&plot)?.ok_or("history bounds")?;
    assert!(left.x() + left.width() <= right.x() && (left.y() - right.y()).abs() < 0.1);
    let point = Point::new(left.x() + 7., left.y() + 10.)?;
    pointer(&mut ui, point, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut ui, point, PointerKind::Release(PointerButton::Primary))?;
    let populated = |ui: &Runtime| {
        ui.inspect().components.iter().any(|c| {
        matches!(c.details.properties.get("notes"), Some(pert_ui::InspectValue::Text(notes)) if !notes.is_empty())
    })
    };
    assert!(populated(&ui));
    let clear = find(&ui, "clear-history")?;
    Driver::new(&mut ui).click(&clear)?;
    Driver::new(&mut ui).settle()?;
    assert!(!populated(&ui));
    let start = Point::new((left.x() + left.width() + right.x()) / 2., left.y() + 20.)?;
    let end = start.offset(100., 0.)?;
    Driver::new(&mut ui).drag(start, end)?;
    assert!(ui.bounds(&keys)?.ok_or("resized keys")?.width() > left.width());
    assert!(ui.bounds(&plot)?.ok_or("resized history")?.width() < right.width());
    global_tools::click(&mut ui, &root, "Note history")?;
    assert!(ui.bounds(&keys)?.ok_or("full keyboard")?.width() >= left.width() + right.width());
    Ok(())
}

#[test]
fn bottom_stripe_restores_both_tools_after_their_headers_hide_them() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let stripe = global_tools::stripe(&ui, &root)?;
    for key in ["keyboard", "note-history"] {
        let panel = ui.find_descendant(&root, key)?.ok_or("panel")?;
        let hide = ui.find_descendant(&panel, "hide")?.ok_or("hide")?;
        Driver::new(&mut ui).click(&hide)?;
        Driver::new(&mut ui).settle()?;
    }
    let items = Driver::new(&mut ui).semantics(&stripe)?.items;
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|item| item.expanded == Some(false)));
    for title in ["Keyboard", "Note history"] {
        global_tools::click(&mut ui, &root, title)?;
    }
    let items = Driver::new(&mut ui).semantics(&stripe)?.items;
    assert_eq!(
        items
            .iter()
            .filter(|item| item.expanded == Some(true))
            .count(),
        2
    );
    for key in ["piano-keys", "note-plot"] {
        assert!(
            ui.inspect()
                .components
                .iter()
                .any(|c| c.key == key && c.visible)
        );
    }
    Ok(())
}

#[test]
fn held_key_keeps_its_instrument_when_following_changes() -> TestResult {
    use perty_project::identity::InstrumentId;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1200., 500., 1.)?)?;
    let a = InstrumentId::try_from(23)?;
    let b = InstrumentId::try_from(24)?;
    let context = context::Instruments::new(
        &ui,
        [(a, "Bass".into()), (b, "Bass".into())].into(),
        Some(a),
    );
    let tools = pert_ui::ToolWindowController::new();
    let audition = playback::Controller::new(
        &ui,
        crate::song::Song::connection_lab()
            .map_err(crate::document::app_error)?
            .core
            .snapshot(),
        &crate::console::Console::new(&ui),
    )?;
    let (keyboard, history) = keyboard::panels(
        &ui,
        crate::icons::Icons::register(&ui)?.as_ref(),
        context.clone(),
        tools.clone(),
        audition.clone(),
    )?;
    let root = ui.mount_tree(
        pert_ui::ToolWindowLayout::new(Label::new("Editor").key("center"))
            .controller(&tools)
            .edge(pert_ui::ToolEdge::Bottom, pert_ui::EdgeMode::Panels)
            .window(keyboard)
            .window(history)
            .key("tools"),
    )?;
    Driver::new(&mut ui).settle()?;
    let pin = ui.find_descendant(&root, "pin-instrument")?.ok_or("pin")?;
    Driver::new(&mut ui).click(&pin)?;
    context.choose(Some("instrument-24"))?;
    assert_eq!(context.target()?.get()?, Some(a));
    let keys = ui.find_descendant(&root, "piano-keys")?.ok_or("keys")?;
    let bounds = ui.bounds(&keys)?.ok_or("bounds")?;
    let at = Point::new(bounds.x() + 7., bounds.y() + 10.)?;
    pointer(&mut ui, at, PointerKind::Press(PointerButton::Primary))?;
    context.toggle_pin()?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(context.target()?.get()?, Some(b));
    let held = |ui: &Runtime, key: &str| {
        ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("held_instrument"),Some(pert_ui::InspectValue::Text(value)) if value==key))
    };
    assert!(held(&ui, "instrument-23"));
    let outside = Point::new(10., 10.)?;
    assert!(!bounds.contains(outside));
    pointer(&mut ui, outside, PointerKind::Move)?;
    assert!(held(&ui, "instrument-23"));
    pointer(
        &mut ui,
        outside,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(held(&ui, ""));
    let wait_for_refusal = |ui: &mut Runtime| -> TestResult {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !audition.status().get()?.contains("Cannot preview") {
            assert!(std::time::Instant::now() < deadline);
            Driver::new(ui).settle()?;
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        Ok(())
    };
    wait_for_refusal(&mut ui)?;
    pointer(&mut ui, at, PointerKind::Press(PointerButton::Primary))?;
    assert!(held(&ui, "instrument-24"));
    wait_for_refusal(&mut ui)?;
    ui.cancel_input()?;
    assert!(held(&ui, ""));
    pointer(&mut ui, at, PointerKind::Press(PointerButton::Primary))?;
    assert!(held(&ui, "instrument-24"));
    pointer(&mut ui, at, PointerKind::Release(PointerButton::Primary))?;
    assert!(held(&ui, ""));
    Ok(())
}

#[test]
fn global_keyboard_follows_tabs_and_can_leave_the_main_window() -> TestResult {
    use pert_ui::{PresentationAction, PresentationStatus};
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let keys = ui.find_descendant(&root, "piano-keys")?.ok_or("keys")?;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("views")?;
    let initial = ui.bounds(&keys)?.ok_or("keyboard bounds")?;
    let held = |ui: &Runtime| {
        ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("held_key"),Some(pert_ui::InspectValue::Text(note)) if !note.is_empty()))
    };
    pointer(
        &mut ui,
        Point::new(initial.x() + 7., initial.y() + 10.)?,
        PointerKind::Press(PointerButton::Primary),
    )?;
    assert!(held(&ui));
    assert!(ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("held_instrument"),Some(pert_ui::InspectValue::Text(key)) if key=="instrument-23")));
    pointer(
        &mut ui,
        Point::new(60., 60.)?,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert!(!held(&ui));
    for tab in ["arrangement", "piano-roll", "mixer", "parameters", "patch"] {
        ui.reveal_child(&tabs, tab)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(ui.bounds(&keys)?, Some(initial));
    }
    let detach = ui
        .find_descendant(&root, "detach-keyboard")?
        .ok_or("detach")?;
    let primary = ui.primary_window();
    Driver::new(&mut ui).click(&detach)?;
    Driver::new(&mut ui).settle()?;
    let mut detached = None;
    for request in ui.take_presentation_requests()? {
        if let PresentationAction::Detach { view, options } = request.action() {
            let prepared = ui.prepare_detach(view, options.clone())?;
            let window = ui.commit_detach(prepared)?;
            request.complete(PresentationStatus::Presented(window.clone()))?;
            detached = Some(window);
        }
    }
    let window = detached.ok_or("no detach request")?;
    ui.select_window(&primary)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.window_of(&keys)?, window);
    assert_eq!(ui.window_of(&tabs)?, primary);
    ui.redock(&window)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.window_of(&keys)?, primary);
    Ok(())
}

#[test]
fn a_category_clears_the_module_browser_and_an_instrument_fills_it() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let tree = ui
        .find_descendant(&root, "instrument-tree")?
        .ok_or("tree")?;
    let modules = ui.find_descendant(&root, "module-tree")?.ok_or("modules")?;
    let shown = |ui: &Runtime| ui.find(&modules, &["module-node-43"]);
    assert!(shown(&ui)?.is_some());
    let category = ui
        .children(&tree)?
        .into_iter()
        .find(|id| ui.key(id).is_ok_and(|key| key.starts_with("category-")))
        .ok_or("category")?;
    Driver::new(&mut ui).click(&category)?;
    assert!(shown(&ui)?.is_none());
    let instrument = ui.find(&tree, &["instrument-23"])?.ok_or("instrument")?;
    Driver::new(&mut ui).click(&instrument)?;
    let filter = shown(&ui)?.ok_or("filter row")?;
    Driver::new(&mut ui).click(&filter)?;
    ui.focus(&modules)?;
    Driver::new(&mut ui).key(KeyCode::ArrowRight)?;
    for branch in ["parameters", "connections", "properties"] {
        assert!(
            ui.find(&modules, &[&format!("module-node-43/{branch}")])?
                .is_none(),
            "{branch}"
        );
    }
    Ok(())
}
