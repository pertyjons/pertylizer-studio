use super::*;

fn add_from_context_menu(
    ui: &mut Runtime,
    root: &WidgetId,
    category: &str,
    label: &str,
) -> Result<(WidgetId, Point), Box<dyn std::error::Error>> {
    let menu = ui
        .find_descendant(root, "module-context")?
        .ok_or("context")?;
    let canvas = ui.find_descendant(&menu, "canvas")?.ok_or("canvas")?;
    let bounds = ui.bounds(&canvas)?.ok_or("canvas bounds")?;
    let point = Point::new(bounds.x() + 10., bounds.y() + 10.)?;
    pointer(ui, point, PointerKind::Press(PointerButton::Secondary))?;
    pointer(ui, point, PointerKind::Release(PointerButton::Secondary))?;
    let mut driver = Driver::new(ui);
    let top = driver.exposed_part(&menu, "items")?;
    let first = driver.semantics(&top)?.items;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].name.as_deref(), Some("New"));
    driver.click_item(&top, 0)?;
    let new = driver.exposed_part(&menu, "submenu/new")?;
    let groups = driver.exposed_part(&new, "items")?;
    let items = driver.semantics(&groups)?.items;
    assert_eq!(
        items.len(),
        perty_project::authoring::presentation::Category::ALL.len()
    );
    let index = items
        .iter()
        .position(|i| i.name.as_deref() == Some(category))
        .ok_or("category")?;
    if items[index].bounds.is_none() {
        driver.key(KeyCode::Home)?;
        for _ in 0..index {
            driver.key(KeyCode::ArrowDown)?;
        }
        driver.settle()?;
    }
    driver.click_item(&groups, index)?;
    let effects = driver.exposed_part(&new, &format!("submenu/{category}"))?;
    let list = driver.exposed_part(&effects, "items")?;
    let index = driver
        .semantics(&list)?
        .items
        .iter()
        .position(|i| i.name.as_deref() == Some(label))
        .ok_or("module")?;
    driver.click_item(&list, index)?;
    driver.settle()?;
    Ok((canvas, point))
}

/// The scale that a canvas opens at.
const INITIAL: f32 = 0.68;

/// Whether a card lies on the grid line closest to where it was put.
fn snapped(shown: f32, wanted: f32, scale: f32) -> bool {
    (shown - wanted).abs() <= 12. * scale + 0.01
}

#[test]
fn background_menu_adds_an_effect_at_the_pointer() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let (canvas, point) = add_from_context_menu(&mut ui, &root, "Effect", "BBD delay")?;
    let selected = ui
        .inspect()
        .components
        .into_iter()
        .find_map(|c| match c.details.properties.get("selected_module") {
            Some(pert_ui::InspectValue::Text(k)) if !k.is_empty() => Some(k.clone()),
            _ => None,
        })
        .ok_or("new effect selected")?;
    let card = ui
        .find_descendant(&canvas, &selected)?
        .ok_or("effect card")?;
    let card = ui.bounds(&card)?.ok_or("card bounds")?;
    assert!(snapped(card.x(), point.x(), INITIAL));
    assert!(snapped(card.y(), point.y(), INITIAL));
    Ok(())
}

#[test]
fn a_failed_canvas_projection_can_retry_the_same_project_edit() -> TestResult {
    let song = crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
    let session = u128::from_be_bytes(song.core.snapshot().revision().instance().as_bytes());
    let node = song.case.as_ref().ok_or("missing fixture")?.cable.to.node;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1440., 900., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    // Reserve one identity in the next projection so the canvas rebuild fails
    // after the first Connect commits. The original canvas stays interactive.
    let conflict = pert_ui::ParameterId::new(session, u128::from(node.as_u64()), "cutoff")?
        .next_incarnation()?;
    let held = ui.remote_parameter(
        conflict,
        pert_ui::ParameterSpec::new("Conflicting binding", 20., 20000., 1200.)?,
    )?;
    let button = ui
        .find_descendant(&root, "connections")?
        .ok_or("connections")?;
    let mut driver = Driver::new(&mut ui);
    driver.click(&button)?;
    driver.type_text("Connect Oscillator")?;
    // A refused pending choice reopens the same picker and keeps the query.
    for expected in ["3", "4"] {
        let mut driver = Driver::new(&mut ui);
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert!(ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("cable_count"),Some(pert_ui::InspectValue::Text(n)) if n==expected)), "expected {expected} cables");
    }
    drop(held);
    Ok(())
}

#[test]
fn choose_create_edit_and_connect_on_the_rendered_fixture() -> TestResult {
    let song = crate::song::Song::connection_lab().map_err(|e| e as Box<dyn std::error::Error>)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1440., 900., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let reset = ui
        .find_descendant(&root, "reset-parameter")?
        .ok_or("reset")?;
    assert!(Driver::new(&mut ui).semantics(&reset)?.disabled);
    for (button, query, count) in [
        (
            "connections",
            "Connect Oscillator 1 · Out → Filter 1 · In",
            "4",
        ),
        (
            "connections",
            "Disconnect Oscillator 1 · Out → Filter 1 · In",
            "3",
        ),
        ("add-module", "LFO", "3"),
    ] {
        let action = ui
            .find_descendant(&root, button)?
            .ok_or("missing patch action")?;
        let mut driver = Driver::new(&mut ui);
        driver.click(&action)?;
        driver.type_text(query)?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert!(ui.inspect().components.iter().any(|c|matches!(c.details.properties.get("cable_count"),Some(pert_ui::InspectValue::Text(n)) if n==count)), "{query}");
    }
    let tree = ui
        .find_descendant(&root, "module-tree")?
        .ok_or("module list")?;
    let selected = ui
        .inspect()
        .components
        .into_iter()
        .find_map(|c| match c.details.properties.get("selected_module") {
            Some(pert_ui::InspectValue::Text(k)) if !k.is_empty() => Some(k.clone()),
            _ => None,
        })
        .ok_or("created module selection")?;
    assert!(ui.find(&tree, &[&format!("module-{selected}")])?.is_some());
    let canvas = ui.find_descendant(&root, "canvas")?.ok_or("canvas")?;
    let card = ui
        .find_descendant(&canvas, &selected)?
        .ok_or("created LFO")?;
    let rate = ui.find_descendant(&card, "rate")?.ok_or("rate help")?;
    let text = ui.find_descendant(&rate, "value")?.ok_or("rate input")?;

    for rate in ["128", "0", "0.125"] {
        let mut driver = Driver::new(&mut ui);
        driver.click(&text)?;
        driver.type_text(rate)?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert_eq!(
            driver.semantics(&text)?.value,
            Some(pert_ui::SemanticValue::Text(rate.to_owned()))
        );
    }
    let knob = ui.find_descendant(&rate, "knob")?.ok_or("rate knob")?;
    for double_click in [false, true] {
        ui.focus(&knob)?;
        let mut driver = Driver::new(&mut ui);
        if double_click {
            driver.click(&knob)?;
            driver.click(&knob)?;
        } else {
            driver.key(KeyCode::Backspace)?;
        }
        driver.settle()?;
        assert_eq!(
            driver.semantics(&text)?.value,
            Some(pert_ui::SemanticValue::Text("1".into()))
        );
        driver.click(&text)?;
        driver.type_text("0.125")?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        assert_eq!(
            driver.semantics(&text)?.value,
            Some(pert_ui::SemanticValue::Text("0.125".into()))
        );
    }

    // Enter activates the newly created module even though it is already selected.
    ui.focus(&tree)?;
    Driver::new(&mut ui).key(KeyCode::Enter)?;
    Driver::new(&mut ui).settle()?;
    let wave = ui
        .find_descendant(
            &root,
            &format!("inspect-module-{selected}/parameters/waveform"),
        )?
        .ok_or("waveform row")?;
    ui.reveal(&wave)?;
    Driver::new(&mut ui).settle()?;
    let wave = ui
        .find_descendant(&wave, "selector")?
        .ok_or("waveform selector")?;
    let mut driver = Driver::new(&mut ui);
    let control = driver.exposed_part(&wave, "control")?;
    let options = driver.exposed_part(&wave, "options")?;
    driver.click(&control)?;
    use perty_core::modulation::LfoWaveform;
    for highlighted in [LfoWaveform::Sine, LfoWaveform::Triangle] {
        if highlighted == LfoWaveform::Triangle {
            driver.key(KeyCode::ArrowDown)?;
        }
        let items = driver.semantics(&options)?.items;
        let row = items
            .iter()
            .find(|row| row.selected)
            .ok_or("highlighted waveform")?;
        assert_eq!(row.description.as_deref(), Some(highlighted.description()));
    }
    driver.key(KeyCode::Escape)?;
    let reset = ui
        .find_descendant(&root, "reset-parameter")?
        .ok_or("reset")?;
    let mut driver = Driver::new(&mut ui);
    assert!(!driver.semantics(&reset)?.disabled);
    driver.click(&reset)?;
    driver.type_text("Modulation rate")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    let card = ui
        .find_descendant(&canvas, &selected)?
        .ok_or("created LFO")?;
    let rate = ui.find_descendant(&card, "rate")?.ok_or("rate help")?;
    let text = ui.find_descendant(&rate, "value")?.ok_or("rate input")?;
    assert_eq!(
        Driver::new(&mut ui).semantics(&text)?.value,
        Some(pert_ui::SemanticValue::Text("1".to_owned()))
    );
    Ok(())
}

#[test]
fn module_drag_survives_detach_and_redock() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let canvas = ui
        .find_descendant(
            &ui.find_descendant(&root, "canvas")?.ok_or("canvas views")?,
            "instrument-23",
        )?
        .ok_or("canvas")?;
    let oscillator = ui.find_descendant(&canvas, "node-42")?.ok_or("node-42")?;
    let before = ui.bounds(&oscillator)?.ok_or("bounds")?;
    let start = Point::new(before.x() + 50.0, before.y() + 20.0)?;
    // Away from the cards beside and below it.
    let end = start.offset(-30.0, -12.0)?;
    Driver::new(&mut ui).drag(start, end)?;
    let moved = ui.bounds(&oscillator)?.ok_or("moved")?;
    assert!(snapped(moved.x(), before.x() - 30., INITIAL));
    assert!(snapped(moved.y(), before.y() - 12., INITIAL));

    let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
    ui.reveal_child(&tabs, "mixer")?;
    Driver::new(&mut ui).settle()?;
    ui.reveal_child(&tabs, "patch")?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.bounds(&oscillator)?, Some(moved));

    // Host-level simulation checks retained ownership, not native OS behavior.
    let patch = ui.find(&tabs, &["patch"])?.ok_or("patch tab")?;
    let prepared = ui.prepare_detach(&patch, NativeWindowOptions::new("Patch Editor")?)?;
    let window = ui.commit_detach(prepared)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.native_windows().len(), 2);
    assert_eq!(
        ui.find_descendant(&patch, "node-42")?,
        Some(oscillator.clone())
    );
    ui.redock(&window)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.native_windows().len(), 1);
    assert_eq!(ui.bounds(&oscillator)?, Some(moved));
    Ok(())
}

#[test]
fn interrupted_drag_restores_position_and_only_record_is_disabled() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let oscillator = ui.find_descendant(&root, "node-42")?.ok_or("node-42")?;
    let before = ui.bounds(&oscillator)?.ok_or("bounds")?;
    let start = Point::new(before.x() + 40.0, before.y() + 20.0)?;
    pointer(&mut ui, start, PointerKind::Press(PointerButton::Primary))?;
    pointer(&mut ui, start.offset(70.0, 0.)?, PointerKind::Move)?;
    ui.command_key_input(CommandKeyInput::new(
        KeyCode::Escape,
        KeyAction::Press,
        CommandKey::Named(KeyCode::Escape),
    ))?;
    ui.command_key_input(CommandKeyInput::new(
        KeyCode::Escape,
        KeyAction::Release,
        CommandKey::Named(KeyCode::Escape),
    ))?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(ui.bounds(&oscillator)?, Some(before));
    for key in ["play", "stop", "loop-song", "record"] {
        let button = ui.find_descendant(&root, key)?.ok_or("transport button")?;
        assert!(!Driver::new(&mut ui).semantics(&button)?.disabled);
    }
    Ok(())
}

#[test]
fn pan_and_zoom_preserve_content_coordinates() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    // Start from the view Home returns to.
    let views = ui.find_descendant(&root, "canvas")?.ok_or("canvas views")?;
    let focus = ui
        .find_descendant(&views, "instrument-23")?
        .ok_or("patch canvas")?;
    ui.focus(&focus)?;
    Driver::new(&mut ui).key(KeyCode::Home)?;
    assert!(ui.validation_report().issues.is_empty());
    let canvas = ui
        .find_descendant(
            &ui.find_descendant(&root, "canvas")?.ok_or("canvas views")?,
            "instrument-23",
        )?
        .ok_or("canvas")?;
    let oscillator = ui.find_descendant(&root, "node-42")?.ok_or("node-42")?;
    let before = ui.bounds(&oscillator)?.ok_or("bounds")?;
    let bounds = ui.bounds(&canvas)?.ok_or("canvas bounds")?;
    let anchor = Point::new(bounds.x() + 10.0, bounds.y() + 10.0)?;
    let pan_end = anchor.offset(30.0, 20.0)?;
    pointer(&mut ui, anchor, PointerKind::Press(PointerButton::Middle))?;
    pointer(&mut ui, pan_end, PointerKind::Move)?;
    pointer(
        &mut ui,
        pan_end,
        PointerKind::Release(PointerButton::Middle),
    )?;
    let panned = ui.bounds(&oscillator)?.ok_or("panned")?;
    assert!((panned.x() - before.x() - 30.0).abs() < 0.01);
    pointer(
        &mut ui,
        anchor,
        PointerKind::Pinch(pert_ui::Magnification::new(1.5)?),
    )?;
    let zoomed = ui.bounds(&oscillator)?.ok_or("zoomed")?;
    assert!((zoomed.width() - before.width() * 1.5).abs() < 0.01);
    let from = Point::new(zoomed.x() + 40.0, zoomed.y() + 20.0)?;
    let to = from.offset(-60.0, 0.)?;
    Driver::new(&mut ui).drag(from, to)?;
    let moved = ui.bounds(&oscillator)?.ok_or("moved")?;
    assert!(snapped(moved.x(), zoomed.x() - 60., 1.5));
    ui.command_key_input(CommandKeyInput::new(
        KeyCode::Home,
        KeyAction::Press,
        CommandKey::Named(KeyCode::Home),
    ))?;
    ui.command_key_input(CommandKeyInput::new(
        KeyCode::Home,
        KeyAction::Release,
        CommandKey::Named(KeyCode::Home),
    ))?;
    Driver::new(&mut ui).settle()?;
    let reset = ui.bounds(&oscillator)?.ok_or("reset")?;
    let distance = (moved.x() - zoomed.x()) / 1.5;
    assert!((reset.x() - before.x() - distance).abs() < 0.01);
    assert_eq!(reset.width(), before.width());
    assert!(ui.validation_report().issues.is_empty());
    Ok(())
}

#[test]
fn overlapping_modules_drag_the_module_painted_on_top() -> TestResult {
    use pert_ui::component::DrawCommand;
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let oscillator = ui.find_descendant(&root, "node-42")?.ok_or("node-42")?;
    let filter = ui.find_descendant(&root, "node-43")?.ok_or("filter")?;
    let bounds = ui.bounds(&oscillator)?.ok_or("bounds")?;
    let from = Point::new(bounds.x() + 30.0, bounds.y() + 20.0)?;
    let to = from.offset(150.0, 0.)?;
    Driver::new(&mut ui).drag(from, to)?;
    let oscillator_before = ui.bounds(&oscillator)?.ok_or("oscillator bounds")?;
    let filter_before = ui.bounds(&filter)?.ok_or("filter bounds")?;
    // Inspect actual painted heading glyph order, not the canvas's own
    // priority implementation: the later heading belongs to the top card.
    let heading = |commands: &[DrawCommand], bounds: pert_ui::Rect| {
        commands.iter().position(|command| match command {
            DrawCommand::DrawMask { rect, .. } => {
                rect.x() > bounds.x()
                    && rect.x() < bounds.x() + 35.0
                    && rect.y() > bounds.y()
                    && rect.y() < bounds.y() + 20.0
            }
            _ => false,
        })
    };
    let scene = ui.paint()?;
    assert!(
        heading(scene.commands(), oscillator_before).ok_or("oscillator heading")?
            > heading(scene.commands(), filter_before).ok_or("filter heading")?
    );
    let modules = ui.find_descendant(&root, "module-tree")?.ok_or("modules")?;
    let row = ui
        .find(&modules, &["module-node-43"])?
        .ok_or("filter row")?;
    Driver::new(&mut ui).click(&row)?;
    let oscillator_before = ui.bounds(&oscillator)?.ok_or("centered oscillator")?;
    let filter_before = ui.bounds(&filter)?.ok_or("centered filter")?;
    let scene = ui.paint()?;
    assert!(
        heading(scene.commands(), oscillator_before).ok_or("oscillator heading")?
            < heading(scene.commands(), filter_before).ok_or("filter heading")?
    );
    let overlap = Point::new(filter_before.x() + 30.0, filter_before.y() + 20.0)?;
    let end = overlap.offset(0., -60.)?;
    Driver::new(&mut ui).drag(overlap, end)?;
    assert_eq!(ui.bounds(&oscillator)?, Some(oscillator_before));
    let filter_after = ui.bounds(&filter)?.ok_or("moved filter")?;
    assert!(snapped(filter_after.y(), filter_before.y() - 60., INITIAL));
    Ok(())
}

#[test]
fn module_content_and_menu_do_not_drag_the_title() -> TestResult {
    let mut ui = crate::test_runtime();
    let root = lab(&mut ui)?;
    let module = ui.find_descendant(&root, "node-42")?.ok_or("module")?;
    let before = ui.bounds(&module)?.ok_or("bounds")?;
    let from = Point::new(before.x() + 40.0, before.y() + 80.0)?;
    let to = from.offset(50.0, 20.0)?;
    Driver::new(&mut ui).drag(from, to)?;
    assert_eq!(ui.bounds(&module)?, Some(before));
    let menu = ui.find(&module, &["options"])?.ok_or("options")?;
    let footer = ui.find_descendant(&module, "footer")?.ok_or("footer")?;
    let status = ui.find_descendant(&footer, "status")?.ok_or("status")?;
    let visible = |ui: &Runtime| -> Result<bool, Box<dyn std::error::Error>> {
        let result = ui.query(&InspectionQuery::components(Selector::id(
            ui.inspection_id(&status)?,
        )));
        Ok(result
            .components
            .first()
            .ok_or("status inspection")?
            .visible)
    };
    let mut driver = Driver::new(&mut ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    driver.click(&trigger)?;
    let items = driver.exposed_part(&menu, "items")?;
    driver.click_item(&items, 0)?;
    assert_eq!(driver.runtime().bounds(&module)?, Some(before));
    assert!(!visible(driver.runtime())?);
    driver.click(&trigger)?;
    driver.click_item(&items, 0)?;
    assert!(visible(driver.runtime())?);
    assert!(driver.runtime().validation_report().issues.is_empty());
    Ok(())
}

fn add_analysis_modules(owner: &SongOwner) -> TestResult {
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1800., 1100., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;

    let root = mount_with_commands(
        &mut ui,
        owner.clone(),
        None,
        None,
        "test".into(),
        commands,
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let mut order: Vec<_> = owner.borrow().core.snapshot().document().data().instruments[0]
        .channel
        .inserts
        .nodes()
        .map(|node| node.id)
        .collect();
    for query in [
        "Oscilloscope",
        "Signal monitor",
        "Spectrum analyzer",
        "Level meter",
    ] {
        if query == "Oscilloscope" {
            add_from_context_menu(&mut ui, &root, "Analysis", query)?;
        } else {
            let add = ui.find_descendant(&root, "add-module")?.ok_or("add")?;
            let mut driver = Driver::new(&mut ui);
            driver.click(&add)?;
            driver.type_text(query)?;
            driver.key(KeyCode::Enter)?;
            driver.settle()?;
        }
        let current = owner.borrow().core.snapshot();
        let instance = &current.document().data().instruments[0];
        let channel = &instance.channel;
        if query != "Signal monitor" {
            let node = channel
                .inserts
                .nodes()
                .find(|node| !order.contains(&node.id))
                .ok_or("new insert")?;
            let module = perty_project::authoring::presentation::module_type(&node.definition)?
                .ok_or("module")?;
            assert_eq!(module.name, query);
            order.push(node.id);
        }
        let id = if query == "Signal monitor" {
            instance
                .patch
                .graph
                .nodes
                .iter()
                .find(|node| {
                    matches!(
                        node.definition,
                        perty_project::graph::NodeDefinition::SignalMonitor(_)
                    )
                })
                .ok_or("voice monitor")?
                .id
        } else {
            *order.last().ok_or("insert")?
        };
        let module = ui
            .find_descendant(&root, &format!("node-{}", id.as_u64()))?
            .ok_or("observer card")?;
        for key in [
            "monitor-graph",
            "monitor-live",
            "monitor-freeze",
            "monitor-mode",
            "monitor-open",
        ] {
            assert!(
                ui.find_descendant(&module, key)?.is_some(),
                "{query} missing {key}"
            );
        }
        assert_eq!(
            channel
                .inserts
                .nodes()
                .map(|node| node.id)
                .collect::<Vec<_>>(),
            order
        );
    }
    let last = format!("node-{}", order.last().ok_or("meter")?.as_u64());
    for (chord, expected, visible) in [
        (
            pert_ui::KeyChord::primary('z'),
            &order[..order.len() - 1],
            false,
        ),
        (pert_ui::KeyChord::primary('z').shifted(), &order[..], true),
    ] {
        let mut driver = Driver::new(&mut ui);
        driver.chord(chord, KeyCode::KeyZ)?;
        driver.settle()?;
        if let Some(card) = ui.find_descendant(&root, &last)? {
            assert!(ui.find_descendant(&card, "monitor-graph")?.is_some());
        }
        assert_eq!(ui.find_descendant(&root, &last)?.is_some(), visible);
        assert_eq!(
            owner.borrow().core.snapshot().document().data().instruments[0]
                .channel
                .inserts
                .nodes()
                .map(|node| node.id)
                .collect::<Vec<_>>(),
            expected
        );
    }
    Ok(())
}

#[test]
fn analysis_modules_follow_the_signal_path_and_preserve_audio() -> TestResult {
    use perty_core::{midi::MidiNote, units::DeviceSampleRate};
    use perty_project::{
        authoring::operations::{GraphEdit, ProjectOperation},
        graph::{GraphEndpoint, NodeDefinition},
    };
    use perty_render::owned_patch::jobs::audition::{Audition, LiveControls};
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable.clone())
        .map_err(crate::document::app_error)?;
    let before = song.core.snapshot();
    let instrument = &before.document().data().instruments[0];
    let prepare = |snapshot| {
        Audition::prepare(
            snapshot,
            instrument.id,
            MidiNote::A4,
            DeviceSampleRate::DVD_QUALITY,
            LiveControls::On,
        )
    };
    let mut reference = prepare(&before)?;
    let owner = Rc::new(std::cell::RefCell::new(song));
    add_analysis_modules(&owner)?;
    let mut song = owner.borrow_mut();
    let snapshot = song.core.snapshot();
    let voice = &snapshot.document().data().instruments[0].patch.graph;
    assert_eq!(voice.nodes.len(), instrument.patch.graph.nodes.len() + 1);
    let monitor = voice
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::SignalMonitor(_)))
        .ok_or("monitor")?
        .id;
    let edge = voice
        .edges
        .iter()
        .find(|e| e.from == cable.from && e.to == cable.to)
        .ok_or("original")?;
    song.apply(ProjectOperation::Graph(GraphEdit::Disconnect {
        graph: voice.id,
        edge: edge.id,
    }))
    .map_err(crate::document::app_error)?;
    let mut input = cable.clone();
    input.to = GraphEndpoint {
        node: monitor,
        port: "in".to_owned().try_into()?,
    };
    let mut output = cable;
    output.from = GraphEndpoint {
        node: monitor,
        port: "out".to_owned().try_into()?,
    };
    for proposal in [input, output] {
        song.connect(proposal).map_err(crate::document::app_error)?;
    }
    let mut monitored = prepare(&song.core.snapshot())?;
    reference.press()?;
    monitored.press()?;
    let mut audible = false;
    for _ in 0..16 {
        let mut a = [0.; 512];
        let mut b = [0.; 512];
        reference.render(&mut a)?;
        monitored.render(&mut b)?;
        audible |= a.iter().any(|sample| *sample != 0.);
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
    }
    assert!(audible);
    Ok(())
}

#[test]
fn parallel_monitor_is_one_edit_and_listening_is_transient() -> TestResult {
    parallel_monitor(false)?;
    parallel_monitor(true)
}

fn parallel_monitor(on_cable: bool) -> TestResult {
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable.clone())
        .map_err(crate::document::app_error)?;
    if on_cable {
        let prior = song.core.snapshot();
        let mut data = prior.document().candidate();
        let note = perty_core::midi::MidiNote::C4;
        data.instruments[0].performance.key_range =
            perty_project::sampling::KeyRange::new(note, note)?;
        song.core = crate::document::open_core(data, prior.assets().clone())
            .map_err(crate::document::app_error)?;
    }
    let before = song.core.snapshot();
    let original = &before.document().data().instruments[0].patch.graph;
    let owner = Rc::new(std::cell::RefCell::new(song));
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1800., 1100., 1.)?)?;
    let commands = commands::Commands::new(&mut ui)?;
    let root = mount_with_commands(
        &mut ui,
        owner.clone(),
        None,
        None,
        "test".into(),
        commands,
        None,
    )?;
    Driver::new(&mut ui).settle()?;
    let menu = |ui: &mut Runtime, point, key: &str| -> TestResult {
        pointer(ui, point, PointerKind::Press(PointerButton::Secondary))?;
        pointer(ui, point, PointerKind::Release(PointerButton::Secondary))?;
        let menu = ui.find_descendant(&root, key)?.ok_or("menu")?;
        let mut driver = Driver::new(ui);
        let list = driver.exposed_part(&menu, "items")?;
        driver.click_item(&list, 0)?;
        driver.settle()?;
        Ok(())
    };
    let osc = ui.find_descendant(&root, "node-42")?.ok_or("oscillator")?;
    let output = ui.find_descendant(&osc, "out-out")?.ok_or("out")?;
    let point = ui.bounds(&output)?.ok_or("socket")?.center();
    let point = if on_cable {
        let filter = ui.find_descendant(&root, "node-43")?.ok_or("filter")?;
        let input = ui.find_descendant(&filter, "in-in")?.ok_or("input")?;
        let other = ui.bounds(&input)?.ok_or("input bounds")?.center();
        Point::new((point.x() + other.x()) * 0.5, (point.y() + other.y()) * 0.5)?
    } else {
        point
    };
    menu(&mut ui, point, "monitor-context")?;
    let after = owner.borrow().core.snapshot();
    let graph = &after.document().data().instruments[0].patch.graph;
    assert_eq!(graph.nodes.len(), original.nodes.len() + 1);
    assert_eq!(graph.edges.len(), original.edges.len() + 1);
    assert!(original.edges.iter().all(|edge| graph.edges.contains(edge)));
    let branch = graph
        .edges
        .iter()
        .find(|e| !original.edges.contains(e))
        .ok_or("branch")?;
    assert_eq!(branch.from, cable.from);
    let key = format!("node-{}", branch.to.node.as_u64());
    for (chord, expected) in [
        (pert_ui::KeyChord::primary('z'), original),
        (pert_ui::KeyChord::primary('z').shifted(), graph),
    ] {
        let mut driver = Driver::new(&mut ui);
        driver.chord(chord, KeyCode::KeyZ)?;
        driver.settle()?;
        assert_eq!(
            &owner.borrow().core.snapshot().document().data().instruments[0]
                .patch
                .graph,
            expected
        );
    }
    let revision = owner.borrow().core.snapshot().revision();
    let card = ui.find_descendant(&root, &key)?.ok_or("monitor")?;
    let bounds = ui.bounds(&card)?.ok_or("bounds")?;
    menu(
        &mut ui,
        Point::new(bounds.x() + 20., bounds.y() + 10.)?,
        "listen-context",
    )?;
    assert_eq!(revision, owner.borrow().core.snapshot().revision());
    assert!(ui.find_descendant(&root, "source-list")?.is_some());
    Ok(())
}

/// The bundled demo's saved columns are narrower than the cards.
#[test]
fn saved_cards_open_apart_and_make_room_when_one_unfolds() -> TestResult {
    let song = crate::song::Song::mod_grid_lab().map_err(crate::document::app_error)?;
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(1600., 1000., 1.)?)?;
    let root = mount_workspace(&mut ui, song)?;
    Driver::new(&mut ui).settle()?;
    let views = ui.find_descendant(&root, "canvas")?.ok_or("canvas")?;
    let canvas = ui.find_descendant(&views, "instrument-5")?.ok_or("patch")?;
    let cards = |ui: &Runtime| -> Result<Vec<pert_ui::Rect>, Box<dyn std::error::Error>> {
        (41..=45)
            .map(|id| {
                let card = ui.find_descendant(&canvas, &format!("node-{id}"))?;
                Ok(ui.bounds(&card.ok_or("card")?)?.ok_or("bounds")?)
            })
            .collect()
    };
    // At least a cell of 24 points, less what text metrics vary by.
    let apart = |cards: &[pert_ui::Rect], scale: f32| {
        let gap = 21. * scale;
        cards.iter().enumerate().all(|(at, a)| {
            cards[..at].iter().all(|b| {
                a.x() >= b.x() + b.width() + gap
                    || b.x() >= a.x() + a.width() + gap
                    || a.y() >= b.y() + b.height() + gap
                    || b.y() >= a.y() + a.height() + gap
            })
        })
    };
    let opened = cards(&ui)?;
    assert!(apart(&opened, INITIAL), "{opened:?}");

    let oscillator = ui
        .find_descendant(&canvas, "node-41")?
        .ok_or("oscillator")?;
    let mut unfolded = 0;
    for index in 0..4 {
        let Some(group) = ui.find_descendant(&oscillator, &format!("group-{index}"))? else {
            continue;
        };
        let before = cards(&ui)?;
        ui.focus(&group)?;
        Driver::new(&mut ui).key(KeyCode::Enter)?;
        Driver::new(&mut ui).settle()?;
        let after = cards(&ui)?;
        if after[0].height() > before[0].height() + 1. {
            unfolded += 1;
        }
        assert!(apart(&after, INITIAL), "{after:?}");
    }
    assert!(unfolded > 0, "no section unfolded");

    // Zooming changes text metrics but moves no card on the canvas.
    let shown = cards(&ui)?;
    for key in [
        "patch-zoom-out",
        "patch-zoom-out",
        "patch-zoom-in",
        "patch-zoom-in",
    ] {
        let button = ui.find_descendant(&root, key)?.ok_or("zoom")?;
        Driver::new(&mut ui).click(&button)?;
        Driver::new(&mut ui).settle()?;
    }
    for (now, then) in cards(&ui)?.iter().zip(&shown) {
        assert!((now.x() - then.x()).abs() < 0.1 && (now.y() - then.y()).abs() < 0.1);
    }
    Ok(())
}
