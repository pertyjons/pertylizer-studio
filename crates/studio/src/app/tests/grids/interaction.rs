//! Interaction regressions at the boundary between the canvas and the workspace.
use super::*;
#[test]
fn gate_drag_and_inspector_survive_history_and_live_edits() -> TestResult {
    let GridLab {
        mut ui,
        root,
        owner,
        session,
        ..
    } = GridLab::mount(
        crate::song::Song::connection_lab().map_err(app_error)?,
        Viewport::new(1920., 1080., 1.)?,
    )?;
    let view = Workspace::Notes;
    session
        .nav
        .show(&mut ui, Editor::Preview(view), Visit::Open)?;
    Driver::new(&mut ui).settle()?;
    session
        .nav
        .grids
        .submit(&mut ui, view, GridEdit::CreateNote)
        .map_err(app_error)?;
    let graph = owner
        .borrow()
        .core
        .snapshot()
        .document()
        .data()
        .note_graphs
        .last()
        .ok_or("note grid")?
        .id;
    for config in creation_presets()?.into_iter().filter(|c| {
        matches!(
            c,
            NoteGridConfig::ProbabilityGate { .. } | NoteGridConfig::NoteLfo { .. }
        )
    }) {
        session
            .nav
            .grids
            .submit(
                &mut ui,
                view,
                GridEdit::AddNote {
                    graph,
                    config,
                    position: None,
                },
            )
            .map_err(app_error)?;
        Driver::new(&mut ui).settle()?;
    }
    let snapshot = owner.borrow().core.snapshot();
    let nodes = &snapshot
        .document()
        .data()
        .note_graphs
        .last()
        .ok_or("note grid")?
        .nodes;
    let from = nodes
        .iter()
        .find(|n| matches!(n.config, NoteGridConfig::NoteLfo { .. }))
        .ok_or("LFO")?
        .id;
    let to = nodes.iter().find(|n| n.id != from).ok_or("gate")?.id;
    let host = ui
        .find_descendant(&root, &format!("{}-host", view.destination().0))?
        .ok_or("host")?;
    let gate = ui.find_descendant(&host, "gate")?.ok_or("toggle")?;
    Driver::new(&mut ui).click(&gate)?;
    let drag = |ui: &mut Runtime| -> TestResult {
        let point = |node: perty_project::identity::NodeId,
                     key: &str|
         -> Result<Point, Box<dyn std::error::Error>> {
            GridLab::socket(ui, &host, &format!("node-{}", node.as_u64()), key)
        };
        let start = point(from, "out-value")?;
        let end = point(to, "in-threshold")?;
        Driver::new(ui).drag(start, end)?;
        Driver::new(ui).settle()?;
        let snapshot = owner.borrow().core.snapshot();
        let grid = snapshot
            .document()
            .data()
            .note_graphs
            .last()
            .ok_or("grid")?;
        assert_eq!(grid.edges.first().ok_or("edge")?.signal, NoteSignal::Gate);
        let grid = Grid::Notes(grid);
        let routes = crate::views::grid::Names::new(grid)
            .and_then(|names| names.routes(grid))
            .map_err(app_error)?;
        let route = routes.first().ok_or("gate route")?;
        assert_eq!((route.from, route.to), (from, to));
        assert!(
            route.label.ends_with(" · Gate Threshold"),
            "{}",
            route.label
        );
        Ok(())
    };
    drag(&mut ui)?;
    Driver::new(&mut ui).chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
    Driver::new(&mut ui).settle()?;
    drag(&mut ui)?;
    let target = ui
        .find_descendant(&host, &format!("node-{}", to.as_u64()))?
        .ok_or("gate card")?;
    assert!(ui.find_descendant(&target, "port-links")?.is_some());
    let tree = ui
        .find_descendant(&host, &format!("{}-module-tree", view.destination().0))?
        .ok_or("tree")?;
    let row = ui
        .find(&tree, &[&format!("module-node-{}", to.as_u64())])?
        .ok_or("row")?;
    Driver::new(&mut ui).click(&row)?;
    Driver::new(&mut ui).settle()?;
    let tabs = ui.find_descendant(&host, "inspect-tabs")?.ok_or("tabs")?;
    ui.reveal_child(&tabs, "details")?;
    Driver::new(&mut ui).settle()?;
    let expected = owner.borrow().core.snapshot().revision().expected();
    owner
        .borrow_mut()
        .write_module_field(expected, to, "/probability", "0.25")
        .map_err(app_error)?;
    crate::song::follow_field(&owner, to, "/probability").map_err(app_error)?;
    Driver::new(&mut ui).settle()?;
    let field = ui
        .find_descendant(&host, &format!("field-{}/probability", to.as_u64()))?
        .ok_or("details")?;
    assert!(
        Driver::new(&mut ui)
            .semantics(&field)?
            .name
            .is_some_and(|name| name.contains('•'))
    );
    for chord in [
        pert_ui::KeyChord::primary('z'),
        pert_ui::KeyChord::primary('z').shifted(),
    ] {
        Driver::new(&mut ui).chord(chord, KeyCode::KeyZ)?;
        Driver::new(&mut ui).settle()?;
        let title = ui
            .find_descendant(&host, "inspect-title")?
            .ok_or("inspector")?;
        assert!(ui.bounds(&title)?.is_some());
        assert!(
            Driver::new(&mut ui)
                .semantics(&title)?
                .name
                .is_some_and(|name| name.ends_with(&to.as_u64().to_string()))
        );
    }
    Ok(())
}

#[test]
fn rollback_preserves_the_original_error_and_selected_graph() -> TestResult {
    let GridLab {
        mut ui,
        root,
        owner,
        session,
        ..
    } = GridLab::mount(
        crate::song::Song::connection_lab().map_err(app_error)?,
        Viewport::new(1360., 860., 1.)?,
    )?;
    let nav = &session.nav;
    let view = Workspace::Notes;
    nav.show(&mut ui, Editor::Preview(view), Visit::Open)?;
    nav.grids
        .submit(&mut ui, view, GridEdit::CreateNote)
        .map_err(app_error)?;
    Driver::new(&mut ui).settle()?;
    let selected = nav.objects.current(view)?;
    let before = owner.borrow().core.snapshot();
    nav.root.replace(None);
    let error = nav
        .grids
        .submit(&mut ui, view, GridEdit::CreateNote)
        .unwrap_err();
    nav.root.replace(Some(root));
    assert!(
        error
            .to_string()
            .starts_with("Studio closed. Grid recovery failed: Studio closed")
    );
    assert_eq!(nav.objects.current(view)?, selected);
    assert_eq!(
        owner.borrow().core.snapshot().document().data().note_graphs,
        before.document().data().note_graphs
    );
    nav.grids.refresh(&mut ui, view).map_err(app_error)?;
    Driver::new(&mut ui).settle()?;
    // Replaying a missing target must leave both the old canvas and its header intact.
    let absent = super::super::super::objects::Object::UnboundGrid(999999.try_into()?);
    nav.show(&mut ui, Editor::Object(absent), Visit::Replay)?;
    assert_eq!(nav.objects.current(view)?, selected);
    Ok(())
}

#[test]
fn pointer_insertion_and_layout_across_document_replacement() -> TestResult {
    let GridLab {
        mut ui,
        root,
        owner,
        session,
        commands,
        ..
    } = GridLab::mount(
        crate::song::Song::connection_lab().map_err(app_error)?,
        Viewport::new(1580., 920., 1.)?,
    )?;
    let view = Workspace::Notes;
    session
        .nav
        .show(&mut ui, Editor::Preview(view), Visit::Open)?;
    session
        .nav
        .grids
        .submit(&mut ui, view, GridEdit::CreateNote)
        .map_err(app_error)?;
    Driver::new(&mut ui).settle()?;
    let before = owner.borrow().core.snapshot();
    let graph = before
        .document()
        .data()
        .note_graphs
        .last()
        .ok_or("note grid")?
        .id;
    let key = format!(
        "scene-{}-{}",
        graph.as_u64(),
        before.revision().ordinal().as_u64()
    );
    let menu = ui.find_descendant(&root, &key)?.ok_or("context")?;
    let canvas = ui
        .find_descendant(&menu, &format!("{}-canvas", view.destination().0))?
        .ok_or("canvas")?;
    let bounds = ui.bounds(&canvas)?.ok_or("bounds")?;
    let point = Point::new(bounds.x() + 80., bounds.y() + 58.)?;
    pointer(&mut ui, point, PointerKind::Press(PointerButton::Secondary))?;
    pointer(
        &mut ui,
        point,
        PointerKind::Release(PointerButton::Secondary),
    )?;
    let mut driver = Driver::new(&mut ui);
    let list = driver.exposed_part(&menu, "items")?;
    assert_eq!(
        driver.semantics(&list)?.items.len(),
        creation_presets()?.len()
    );
    driver.click_item(&list, 0)?;
    driver.settle()?;
    let after = owner.borrow().core.snapshot();
    let saved = layouts(after.document().data(), graph);
    assert_eq!(saved.len(), 1);
    let host = ui
        .find_descendant(&root, &format!("{}-host", view.destination().0))?
        .ok_or("host")?;
    let card = ui
        .find_descendant(&host, &format!("node-{}", saved[0].node.as_u64()))?
        .ok_or("card")?;
    let shown = ui.bounds(&card)?.ok_or("card bounds")?;
    // The card lies on the grid line closest to the pointer.
    let near = |shown: f32, wanted: f32| (shown - wanted).abs() <= 12. * 0.68 + 0.01;
    assert!(near(shown.x(), point.x()) && near(shown.y(), point.y()));
    let prior = super::super::super::layout::capture(&ui, &root);
    let close = owner.borrow().core.close_intent().map_err(app_error)?;
    let next = Rc::new(std::cell::RefCell::new(
        crate::song::Song::connection_lab().map_err(app_error)?,
    ));
    let mounted = mount_with_commands(
        &mut ui,
        next,
        None,
        None,
        "other".into(),
        commands.clone(),
        Some((&root, close)),
    )?;
    Driver::new(&mut ui).settle()?;
    commands
        .session()?
        .nav
        .defaults
        .mount(&mut ui, &mounted, Some(prior))
        .map_err(app_error)?;
    Ok(())
}

#[test]
fn collapsed_auto_inspector_waits_for_a_new_selection() -> TestResult {
    let mut lab = GridLab::mount(
        crate::song::Song::note_grid_lab().map_err(app_error)?,
        Viewport::new(1580., 920., 1.)?,
    )?;
    let view = Workspace::Notes;
    lab.open(view)?;
    let host = lab.host(view)?;
    let ui = &mut lab.ui;
    let tree = ui
        .find_descendant(&host, &format!("{}-module-tree", view.destination().0))?
        .ok_or("tree")?;
    let snap = lab.owner.borrow().core.snapshot();
    let graph = snap.document().data().note_graphs[0].id;
    let first = snap.document().data().note_graphs[0].nodes[0].id;
    let row = ui
        .find(&tree, &[&crate::views::graph::selection_key(first)])?
        .ok_or("module row")?;
    Driver::new(ui).click(&row)?;
    Driver::new(ui).settle()?;
    let mode = ui.find_descendant(&host, "inspector-mode")?.ok_or("mode")?;
    let mut driver = Driver::new(ui);
    let trigger = driver.exposed_part(&mode, "trigger")?;
    let items = driver.exposed_part(&mode, "items")?;
    driver.click(&trigger)?;
    driver.click_item(&items, 1)?;
    driver.settle()?;
    let stripe = ui.find_descendant(&host, "stripe-right")?.ok_or("stripe")?;
    let r = ui.bounds(&stripe)?.ok_or("stripe bounds")?;
    Driver::new(ui).click_at(Point::new(r.x() + 12., r.y() + 12.)?)?;
    Driver::new(ui).settle()?;
    assert!(
        !lab.session
            .nav
            .grids
            .inspector_open(graph)
            .map_err(app_error)?
    );
    lab.session
        .nav
        .grids
        .submit(
            ui,
            view,
            GridEdit::Output {
                graph,
                output: NoteGridOutput::Source,
            },
        )
        .map_err(app_error)?;
    Driver::new(ui).settle()?;
    assert!(
        !lab.session
            .nav
            .grids
            .inspector_open(graph)
            .map_err(app_error)?
    );
    for chord in [
        pert_ui::KeyChord::primary('z'),
        pert_ui::KeyChord::primary('z').shifted(),
    ] {
        Driver::new(ui).chord(chord, KeyCode::KeyZ)?;
        Driver::new(ui).settle()?;
        assert!(
            !lab.session
                .nav
                .grids
                .inspector_open(graph)
                .map_err(app_error)?
        );
    }
    let next = snap.document().data().note_graphs[0].nodes[1].id;
    let card = ui
        .find_descendant(&host, &format!("node-{}", next.as_u64()))?
        .ok_or("card")?;
    let rect = ui.bounds(&card)?.ok_or("card bounds")?;
    Driver::new(ui).click_at(Point::new(rect.center().x(), rect.y() + 8.)?)?;
    Driver::new(ui).settle()?;
    assert!(
        lab.session
            .nav
            .grids
            .inspector_open(graph)
            .map_err(app_error)?
    );
    assert!(ui.find_descendant(&host, "inspect-tabs")?.is_some());
    let grids = &lab.session.nav.grids;
    assert_eq!(grids.inspected_node(graph).map_err(app_error)?, Some(next));
    for edge in &snap.document().data().note_graphs[0].edges {
        if edge.from == next || edge.to == next {
            grids
                .submit(
                    ui,
                    view,
                    GridEdit::Disconnect {
                        graph,
                        edge: edge.id,
                    },
                )
                .map_err(app_error)?;
        }
    }
    grids
        .submit(ui, view, GridEdit::Remove { graph, node: next })
        .map_err(app_error)?;
    Driver::new(ui).settle()?;
    assert_eq!(grids.inspected_node(graph).map_err(app_error)?, None);
    Ok(())
}
