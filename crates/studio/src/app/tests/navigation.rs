use super::super::{
    objects::Object,
    preview::Workspace,
    workspace::{Editor, Visit},
};
use super::*;
use perty_project::authoring::operations::{DeleteEntity, ProjectOperation};

fn example() -> Result<(Runtime, WidgetId, Rc<Session>), Box<dyn std::error::Error>> {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let owner = Rc::new(std::cell::RefCell::new(
        crate::song::Song::open().map_err(crate::document::app_error)?,
    ));
    let root = mount_with_commands(
        &mut ui,
        owner,
        None,
        None,
        "test".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let session = commands.session()?;
    Ok((ui, root, session))
}

#[test]
fn placement_round_trip() -> TestResult {
    let (mut ui, root, session) = example()?;
    let owner = session.owner.clone();
    let nav = &session.nav;
    let before = owner.borrow().core.snapshot().revision();
    nav.show(
        &mut ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    let Some(source @ Object::Placement(id)) = nav.objects.current(Workspace::Arrangement)? else {
        return Err("no placement".into());
    };
    let snapshot = owner.borrow().core.snapshot();
    let mut placements = snapshot
        .document()
        .data()
        .placements
        .iter()
        .filter_map(|p| match p {
            perty_project::timeline::Placement::Pattern(p) => Some(p),
            _ => None,
        });
    let pattern = placements.next().ok_or("first placement")?.pattern;
    let other = placements.next().ok_or("second placement")?.id;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    let arrangement = ui.find(&tabs, &["arrangement"])?.ok_or("arrangement")?;
    let open = ui
        .find_descendant(&arrangement, "related-object")?
        .ok_or("pattern link")?;
    Driver::new(&mut ui).click(&open)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(
        nav.objects.current(Workspace::Patterns)?,
        Some(Object::Pattern(pattern))
    );
    let step = |ui: &mut Runtime, back| -> TestResult {
        let entry = if back {
            nav.history.back()?
        } else {
            nav.history.forward()?
        }
        .ok_or("visit")?;
        nav.show(ui, *entry.value(), Visit::Replay)?;
        Driver::new(ui).settle()?;
        Ok(())
    };
    nav.objects
        .select(Object::Placement(other))?
        .ok_or("other placement")?;
    assert_eq!(
        nav.objects.current(Workspace::Arrangement)?,
        Some(Object::Placement(other))
    );
    step(&mut ui, true)?;
    assert_eq!(nav.objects.current(Workspace::Arrangement)?, Some(source));
    assert_eq!(
        ui.focused(),
        ui.find_descendant(&arrangement, "next-object")?
    );
    step(&mut ui, false)?;
    assert_eq!(owner.borrow().core.snapshot().revision(), before);
    ui.reveal_child(&tabs, "arrangement")?;
    let prepared = ui.prepare_detach(&arrangement, NativeWindowOptions::new("Arrangement")?)?;
    let window = ui.commit_detach(prepared)?;
    ui.select_window(&ui.primary_window())?;
    step(&mut ui, true)?;
    let request = ui.take_presentation_requests()?.pop().ok_or("activation")?;
    assert!(matches!(request.action(),pert_ui::PresentationAction::Activate(id) if id==&window));
    request.complete(pert_ui::PresentationStatus::ActivationUnsupported(
        window.clone(),
    ))?;
    Driver::new(&mut ui).settle()?;
    assert!(nav.window_status.get()?.contains("Arrangement window"));
    ui.select_window(&window)?;
    assert_eq!(
        ui.focused(),
        ui.find_descendant(&arrangement, "next-object")?
    );
    let origin = ui.focused();
    Driver::new(&mut ui).chord(pert_ui::KeyChord::primary(','), KeyCode::Comma)?;
    let primary = ui.primary_window();
    let request = ui
        .take_presentation_requests()?
        .pop()
        .ok_or("activate settings")?;
    assert!(matches!(request.action(),pert_ui::PresentationAction::Activate(id) if id==&primary));
    request.complete(pert_ui::PresentationStatus::ActivationRequested(
        primary.clone(),
    ))?;
    ui.select_window(&primary)?;
    Driver::new(&mut ui).settle()?;
    Driver::new(&mut ui).key(KeyCode::Escape)?;
    Driver::new(&mut ui).settle()?;
    let request = ui
        .take_presentation_requests()?
        .pop()
        .ok_or("restore editor")?;
    assert!(matches!(request.action(),pert_ui::PresentationAction::Activate(id) if id==&window));
    request.complete(pert_ui::PresentationStatus::ActivationRequested(
        window.clone(),
    ))?;
    ui.select_window(&window)?;
    assert_eq!(ui.focused(), origin);
    ui.select_window(&ui.primary_window())?;
    nav.recover_windows(&ui)?;
    let request = ui.take_presentation_requests()?.pop().ok_or("redock")?;
    assert!(matches!(request.action(),pert_ui::PresentationAction::Redock(id) if id==&window));
    ui.redock(&window)?;
    request.complete(pert_ui::PresentationStatus::Presented(ui.primary_window()))?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.native_windows().len(), 1);
    step(&mut ui, false)?;
    owner
        .borrow_mut()
        .apply(ProjectOperation::Delete(DeleteEntity::Placement(id)))
        .map_err(crate::document::app_error)?;
    assert_eq!(nav.objects.current(Workspace::Arrangement)?, None);
    step(&mut ui, true)?;
    assert_eq!(nav.objects.current(Workspace::Arrangement)?, None);
    assert!(nav.status.get()?.contains("no longer exists"));
    assert_eq!(
        nav.objects.current(Workspace::Patterns)?,
        Some(Object::Pattern(pattern))
    );
    let observer = owner
        .borrow_mut()
        .core
        .projection
        .replace(Box::new(|_| Err(RuntimeError::Unmounted)));
    let revision = owner.borrow().core.snapshot().revision();
    owner
        .borrow_mut()
        .core
        .change_history(
            revision.expected(),
            perty_project::authoring::operations::HistoryDirection::Undo,
        )
        .map_err(crate::document::app_error)?;
    let status = owner.borrow().core.status.clone().ok_or("status")?;
    assert!(
        status
            .get()?
            .contains("Could not refresh project selections")
    );
    nav.show(&mut ui, Editor::Object(source), Visit::Replay)?;
    assert_eq!(nav.objects.current(Workspace::Arrangement)?, Some(source));
    owner.borrow_mut().core.projection = observer;
    let mut driver = Driver::new(&mut ui);
    driver.chord(pert_ui::KeyChord::primary('z').shifted(), KeyCode::KeyZ)?;
    driver.settle()?;
    let message = nav.status.get()?;
    assert!(
        message.contains("Redo completed") && message.contains(&source.label()),
        "{message}"
    );
    assert_eq!(nav.objects.current(Workspace::Arrangement)?, None);
    nav.show(&mut ui, Editor::Patch, Visit::Open)?;
    assert!(!nav.history.state().get()?.can_go_forward());
    Ok(())
}

#[test]
fn resized_workspace() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let find = |ui: &Runtime, key: &str| {
        ui.find_descendant(&root, key)?
            .ok_or(RuntimeError::Unmounted)
    };
    for (w, h) in [(1280., 820.), (900., 600.), (640., 480.)] {
        for zoom in [1., 1.25] {
            ui.set_viewport(Viewport::new(w, h, 1.)?)?;
            ui.ui_settings().set_zoom(pert_ui::UiZoom::new(zoom)?)?;
            for toggle in ["Keyboard", "Note history", "Keyboard", "Note history"] {
                Driver::new(&mut ui).settle()?;
                let screen =
                    pert_ui::Rect::new(0., 0., ui.viewport().width(), ui.viewport().height())?;
                let viewport = ui
                    .bounds(&find(&ui, "editor-viewport")?)?
                    .ok_or("editor viewport")?
                    .intersection(screen);
                let click_row = |ui: &mut Runtime, row: &WidgetId| -> TestResult {
                    assert!(ui.reveal(row)?.is_revealed());
                    let bounds = ui.bounds(row)?.ok_or("row")?;
                    let center = bounds.center();
                    assert!(
                        viewport.contains(center),
                        "{w} {zoom} {bounds:?} {viewport:?}"
                    );
                    Driver::new(ui).click(row)?;
                    Ok(())
                };
                let tree = find(&ui, "instrument-tree")?;
                let modules = find(&ui, "module-tree")?;
                let category = ui
                    .children(&tree)?
                    .into_iter()
                    .find(|row| ui.key(row).is_ok_and(|k| k.starts_with("category-")))
                    .ok_or("category")?;
                click_row(&mut ui, &category)?;
                assert!(ui.find(&modules, &["module-node-42"])?.is_none());
                let instrument = ui.find(&tree, &["instrument-23"])?.ok_or("instrument")?;
                click_row(&mut ui, &instrument)?;
                let oscillator = ui
                    .find(&modules, &["module-node-42"])?
                    .ok_or("oscillator")?;
                click_row(&mut ui, &oscillator)?;
                assert_eq!(canvas_trace(&ui)?.1, "node-42");
                let sidebar = find(&ui, "toggle-patch-panels")?;
                click_row(&mut ui, &sidebar)?;
                click_row(&mut ui, &sidebar)?;
                assert_eq!(canvas_trace(&ui)?.1, "node-42");
                let stripe = global_tools::stripe(&ui, &root)?;
                let buttons = ui.bounds(&stripe)?.ok_or("stripe")?;
                let status = ui.bounds(&find(&ui, "status-bar")?)?.ok_or("status")?;
                assert!(buttons.y() + buttons.height() <= status.y() + 0.01);
                assert_eq!(buttons.intersection(screen), buttons);
                for key in ["status-bar", "status-help"] {
                    let area = ui.bounds(&find(&ui, key)?)?.ok_or("footer control")?;
                    assert!(area.width() > 0. && area.height() > 0.);
                    assert_eq!(area.intersection(screen), area, "{key} {w} {zoom}");
                }
                let visible = |ui: &Runtime| {
                    ui.inspect().components.iter().any(|c| {
                        c.visible
                            && c.key
                                == if toggle == "Keyboard" {
                                    "piano-keys"
                                } else {
                                    "note-plot"
                                }
                    })
                };
                let before = visible(&ui);
                ui.focus(&stripe)?;
                let mut driver = Driver::new(&mut ui);
                driver.key(KeyCode::Home)?;
                if toggle == "Note history" {
                    driver.key(KeyCode::ArrowRight)?;
                }
                driver.key(KeyCode::Space)?;
                driver.settle()?;
                assert_ne!(before, visible(&ui), "{toggle} at {w} {zoom}");
            }
        }
    }
    Ok(())
}

#[test]
fn graph_links_return_to_the_binding_owner() -> TestResult {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/examples/native-projects/Chrome & Graph Teaching Demo.ptz.zip");
    let song = crate::song::Song::open_native(&path).map_err(crate::document::app_error)?;
    let owner = Rc::new(std::cell::RefCell::new(song));
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1280., 820., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let root = mount_with_commands(
        &mut ui,
        owner,
        None,
        None,
        "graphs".into(),
        commands.clone(),
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let session = commands.session()?;
    let nav = &session.nav;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    for view in [Workspace::Notes, Workspace::Modulation] {
        nav.show(&mut ui, Editor::Preview(view), Visit::Open)?;
        let binding = nav.objects.current(view)?.ok_or("binding")?;
        let expected = match binding {
            Object::NoteFx(pattern, None, _) => Object::Pattern(pattern),
            Object::Modulation(_, Some(track)) => Object::Track(track),
            _ => return Err("unexpected teaching demo binding".into()),
        };
        for (from, to) in [(binding, expected), (expected, binding)] {
            let tab = ui
                .find(&tabs, &[from.workspace().destination().0])?
                .ok_or("tab")?;
            let link = ui.find_descendant(&tab, "related-object")?.ok_or("link")?;
            unfold(&mut ui, &link)?;
            ui.focus(&link)?;
            let mut driver = Driver::new(&mut ui);
            driver.key(KeyCode::Enter)?;
            driver.settle()?;
            assert_eq!(nav.objects.current(to.workspace())?, Some(to));
            assert_eq!(
                *nav.history.current().get()?.ok_or("visit")?.value(),
                Editor::Object(to)
            );
        }
    }
    Ok(())
}

#[test]
fn previous_keeps_keyboard_focus() -> TestResult {
    let (mut ui, root, session) = example()?;
    let nav = &session.nav;
    nav.show(
        &mut ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    let tab = ui.find(&tabs, &["arrangement"])?.ok_or("arrangement")?;
    let previous = ui
        .find_descendant(&tab, "previous-object")?
        .ok_or("previous")?;
    ui.focus(&previous)?;
    let snapshot = session.owner.borrow().core.snapshot();
    let mut expected = snapshot
        .document()
        .data()
        .placements
        .iter()
        .rev()
        .filter_map(|p| match p {
            perty_project::timeline::Placement::Pattern(p) => Some(Object::Placement(p.id)),
            _ => None,
        });
    for key in [KeyCode::Space, KeyCode::Enter] {
        let mut driver = Driver::new(&mut ui);
        driver.key(key)?;
        driver.settle()?;
        assert_eq!(ui.focused().as_ref(), Some(&previous));
        assert_eq!(
            nav.objects.current(Workspace::Arrangement)?,
            Some(expected.next().ok_or("placement")?)
        );
    }
    Ok(())
}

#[test]
fn failed_link_keeps_forward_branch() -> TestResult {
    let (mut ui, root, session) = example()?;
    let nav = &session.nav;
    nav.show(
        &mut ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    let tab = ui.find(&tabs, &["arrangement"])?.ok_or("arrangement")?;
    let link = ui.find_descendant(&tab, "related-object")?.ok_or("link")?;
    let prepared = ui.prepare_detach(&tab, NativeWindowOptions::new("Arrangement")?)?;
    let window = ui.commit_detach(prepared)?;
    ui.select_window(&ui.primary_window())?;
    nav.show(&mut ui, Editor::Patch, Visit::Open)?;
    nav.show(&mut ui, Editor::Start, Visit::Open)?;
    let back = nav.history.back()?.ok_or("back")?;
    nav.show(&mut ui, *back.value(), Visit::Replay)?;
    let before = nav.history.state().get()?;
    assert!(before.can_go_forward());
    ui.set_window_visible(false)?;
    ui.select_window(&window)?;
    unfold(&mut ui, &link)?;
    Driver::new(&mut ui).click(&link)?;
    Driver::new(&mut ui).settle()?;
    assert!(
        nav.status.get()?.contains("Could not show Patterns"),
        "{}",
        nav.status.get()?
    );
    assert_eq!(nav.history.state().get()?, before);
    Ok(())
}

#[test]
fn detached_activation_keeps_missing_object_notice() -> TestResult {
    let (mut ui, root, session) = example()?;
    let nav = &session.nav;
    nav.show(
        &mut ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    let Some(Object::Placement(id)) = nav.objects.current(Workspace::Arrangement)? else {
        return Err("placement".into());
    };
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    let tab = ui.find(&tabs, &["arrangement"])?.ok_or("arrangement")?;
    let prepared = ui.prepare_detach(&tab, NativeWindowOptions::new("Arrangement")?)?;
    let window = ui.commit_detach(prepared)?;
    ui.select_window(&ui.primary_window())?;
    nav.show(&mut ui, Editor::Patch, Visit::Open)?;
    session
        .owner
        .borrow_mut()
        .apply(ProjectOperation::Delete(DeleteEntity::Placement(id)))
        .map_err(crate::document::app_error)?;
    let back = nav.history.back()?.ok_or("back")?;
    nav.show(&mut ui, *back.value(), Visit::Replay)?;
    let request = ui.take_presentation_requests()?.pop().ok_or("activation")?;
    request.complete(pert_ui::PresentationStatus::ActivationUnsupported(window))?;
    Driver::new(&mut ui).settle()?;
    let footer = ui.find_descendant(&root, "status-bar")?.ok_or("footer")?;
    let status = ui.find_descendant(&footer, "status")?.ok_or("status")?;
    let text = Driver::new(&mut ui)
        .semantics(&status)?
        .name
        .ok_or("message")?;
    assert!(
        text.contains("no longer exists") && text.contains("Select the Arrangement window"),
        "{text}"
    );
    Ok(())
}

#[test]
fn stale_window_does_not_block_recovery() -> TestResult {
    let (mut ui, root, session) = example()?;
    let nav = &session.nav;
    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    let patch = ui.find(&tabs, &["patch"])?.ok_or("patch")?;
    let detach = |ui: &mut Runtime| -> Result<_, RuntimeError> {
        let prepared = ui.prepare_detach(&patch, NativeWindowOptions::new("Patch Editor")?)?;
        let window = ui.commit_detach(prepared)?;
        ui.select_window(&ui.primary_window())?;
        Ok(window)
    };
    let stale = detach(&mut ui)?;
    ui.redock(&stale)?;
    ui.reveal_child(&tabs, "patch")?;
    Driver::new(&mut ui).settle()?;
    let live = detach(&mut ui)?;
    nav.return_windows([stale, live.clone()].into_iter(), |window| {
        ui.request_redock(window)
    })?;
    let message = nav.window_status.get()?;
    assert!(
        message.contains("Sent 1") && message.contains("Could not send 1"),
        "{message}"
    );
    let request = ui.take_presentation_requests()?.pop().ok_or("redock")?;
    assert!(matches!(request.action(),pert_ui::PresentationAction::Redock(id) if id==&live));
    ui.redock(&live)?;
    request.complete(pert_ui::PresentationStatus::Presented(ui.primary_window()))?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.native_windows().len(), 1);
    Ok(())
}

#[test]
fn appearance_menu_and_status_controls_share_runtime_settings() -> TestResult {
    use pert_ui::{Density, ThemeMode, UiZoom};
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let footer = ui
        .find_descendant(&root, "status-bar")?
        .ok_or("status bar")?;
    let click = |ui: &mut Runtime, key: &str| -> TestResult {
        let button = ui.find_descendant(&footer, key)?.ok_or("zoom button")?;
        let mut driver = Driver::new(ui);
        driver.click(&button)?;
        driver.settle()?;
        Ok(())
    };
    let zoom = ui.ui_settings();
    click(&mut ui, "zoom-in")?;
    assert_eq!(zoom.zoom()?, UiZoom::new(1.1)?);
    choose(&mut ui, "Zoom in")?;
    let value = ui
        .find_descendant(&footer, "zoom-value")?
        .ok_or("zoom percentage")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&value)?.name.as_deref(),
        Some("125%")
    );
    click(&mut ui, "zoom-out")?;
    assert_eq!(zoom.zoom()?, UiZoom::new(1.1)?);
    choose(&mut ui, "Reset zoom (1:1)")?;
    assert_eq!(zoom.zoom()?, UiZoom::default());
    choose(&mut ui, "Zoom out")?;
    assert_eq!(zoom.zoom()?, UiZoom::new(0.9)?);
    click(&mut ui, "zoom-reset")?;
    assert_eq!(zoom.zoom()?, UiZoom::default());
    for (name, mode) in [("Light", ThemeMode::Light), ("Dark", ThemeMode::Dark)] {
        choose(&mut ui, name)?;
        assert_eq!(ui.theme().mode()?, mode);
    }
    for (name, density) in [
        ("Compact", Density::Compact),
        ("Comfortable", Density::Comfortable),
        ("Standard", Density::Standard),
    ] {
        choose(&mut ui, name)?;
        assert_eq!(ui.theme().density()?, density);
    }
    ui.set_viewport(Viewport::new(640., 480., 1.)?)?;
    zoom.set_zoom(UiZoom::MAX)?;
    Driver::new(&mut ui).settle()?;
    click(&mut ui, "zoom-reset")?;
    assert_eq!(zoom.zoom()?, UiZoom::default());
    Ok(())
}

fn choose(ui: &mut Runtime, name: &str) -> TestResult {
    let mut driver = Driver::new(ui);
    for key in [
        KeyCode::F10,
        KeyCode::Home,
        KeyCode::ArrowRight,
        KeyCode::ArrowRight,
        KeyCode::ArrowRight,
        KeyCode::ArrowDown,
        KeyCode::Home,
        KeyCode::ArrowRight,
        KeyCode::Home,
    ] {
        driver.key(key)?;
    }
    let menu = ui.focused().ok_or("appearance")?;
    let mut driver = Driver::new(ui);
    let steps = driver
        .semantics(&menu)?
        .items
        .iter()
        .filter(|item| !item.disabled)
        .position(|item| item.name.as_deref() == Some(name))
        .ok_or_else(|| format!("Missing {name}"))?;
    for _ in 0..steps {
        driver.key(KeyCode::ArrowDown)?;
    }
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    Ok(())
}

#[test]
fn appearance_fonts_preview_cancel_apply_and_restore() -> TestResult {
    use pert_ui::FontRole;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(900., 600., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    commands.preferences.fixture_fonts();
    let owner = Rc::new(std::cell::RefCell::new(
        crate::song::Song::connection_lab().map_err(crate::document::app_error)?,
    ));
    let root = mount_with_commands(
        &mut ui,
        owner,
        None,
        None,
        "fonts-test".into(),
        commands,
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let body = ui.fonts().default_font(FontRole::Body)?;
    let mono = ui.fonts().default_font(FontRole::Monospace)?;
    let click = |ui: &mut Runtime, key: &str| -> TestResult {
        let button = ui
            .find_descendant(&root, key)?
            .ok_or_else(|| format!("missing {key}"))?;
        let mut driver = Driver::new(ui);
        driver.click(&button)?;
        driver.settle()?;
        Ok(())
    };
    let pick = |ui: &mut Runtime, key: &str, name: &str| -> TestResult {
        click(ui, key)?;
        let mut driver = Driver::new(ui);
        driver.type_text(name)?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        Ok(())
    };
    choose(&mut ui, "Fonts…")?;
    pick(&mut ui, "choose-interface", "Noto Sans")?;
    assert_eq!(body, ui.fonts().default_font(FontRole::Body)?);
    if let Some(dir) = std::env::var_os("STUDIO_FONT_PREVIEW") {
        ui.set_capture_support(true);
        let pending = ui.request_capture(CaptureRequest::new(CaptureTarget::window(
            &ui.primary_window(),
        )));
        ui.flush(ui.now())?;
        CpuRenderer::new().serve_captures(&mut ui);
        std::fs::write(
            std::path::PathBuf::from(dir).join("fonts.png"),
            pending.try_reply()?.value?.image.encode_png(),
        )?;
    }
    click(&mut ui, "cancel-fonts")?;
    choose(&mut ui, "Fonts…")?;
    pick(&mut ui, "choose-monospace", "Noto Sans Mono")?;
    click(&mut ui, "apply-fonts")?;
    assert_ne!(mono, ui.fonts().default_font(FontRole::Monospace)?);
    assert_eq!(body, ui.fonts().default_font(FontRole::Body)?);
    choose(&mut ui, "Fonts…")?;
    pick(&mut ui, "choose-interface", "Noto Sans")?;
    click(&mut ui, "apply-fonts")?;
    assert_ne!(body, ui.fonts().default_font(FontRole::Body)?);
    choose(&mut ui, "Fonts…")?;
    click(&mut ui, "restore-fonts")?;
    click(&mut ui, "apply-fonts")?;
    assert_eq!(body, ui.fonts().default_font(FontRole::Body)?);
    assert_eq!(mono, ui.fonts().default_font(FontRole::Monospace)?);
    Ok(())
}
