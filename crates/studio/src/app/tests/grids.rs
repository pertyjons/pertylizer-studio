use super::*;
use crate::{
    app::{
        preview::Workspace,
        workspace::{Editor, Visit},
    },
    document::app_error,
    views::grid::{Grid, layouts},
};
use perty_project::{
    authoring::{operations::GridEdit, presentation::note_grid::creation_presets},
    automation::{AbsoluteTarget, TargetOwner},
    mod_grid::{ModCombine, ModGridConfig, ModGridTarget, ModTransportSource, TargetRelativeDepth},
    note_grid::{NoteGridConfig, NoteGridOutput, NoteInput, NoteSignal},
    values::ParameterKey,
};

struct GridLab {
    ui: Runtime,
    root: WidgetId,
    owner: SongOwner,
    session: Rc<Session>,
    commands: commands::Commands,
}
impl GridLab {
    fn mount(
        song: crate::song::Song,
        viewport: Viewport,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(viewport)?;
        let commands = commands::Commands::new(&mut ui)?;
        let owner = Rc::new(std::cell::RefCell::new(song));
        let root = mount_with_commands(
            &mut ui,
            owner.clone(),
            None,
            None,
            "grids".into(),
            commands.clone(),
            None,
        )?;
        let session = commands.session()?;
        Driver::new(&mut ui).settle()?;
        Ok(Self {
            ui,
            root,
            owner,
            session,
            commands,
        })
    }
    fn open(&mut self, view: Workspace) -> TestResult {
        self.session
            .nav
            .show(&mut self.ui, Editor::Preview(view), Visit::Open)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }
    fn host(&self, view: Workspace) -> Result<WidgetId, Box<dyn std::error::Error>> {
        self.ui
            .find_descendant(&self.root, &format!("{}-host", view.destination().0))?
            .ok_or_else(|| "grid host".into())
    }
    fn socket(
        ui: &Runtime,
        host: &WidgetId,
        card: &str,
        port: &str,
    ) -> Result<Point, Box<dyn std::error::Error>> {
        let socket = within(ui, host, card, port)?.ok_or("socket")?;
        Ok(ui.bounds(&socket)?.ok_or("socket bounds")?.center())
    }
}

#[test]
fn grid_workspaces_create_move_connect_undo_and_save() -> TestResult {
    let GridLab {
        mut ui,
        root,
        owner,
        session,
        ..
    } = GridLab::mount(
        crate::song::Song::connection_lab().map_err(app_error)?,
        Viewport::new(1480., 900., 1.)?,
    )?;
    Driver::new(&mut ui).settle()?;
    for view in [Workspace::Notes, Workspace::Modulation] {
        let notes = view == Workspace::Notes;
        session
            .nav
            .show(&mut ui, Editor::Preview(view), Visit::Open)?;
        Driver::new(&mut ui).settle()?;
        let host = ui
            .find_descendant(&root, &format!("{}-host", view.destination().0))?
            .ok_or("grid host")?;
        let create = ui.find_descendant(&host, "new-grid")?.ok_or("new grid")?;
        ui.focus(&create)?;
        Driver::new(&mut ui).key(KeyCode::Enter)?;
        Driver::new(&mut ui).settle()?;
        let snapshot = owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        let graph = if notes {
            data.note_graphs.last().ok_or("no notes")?.id
        } else {
            data.mod_grids.last().ok_or("no mods")?.data().id
        };
        let edits = if notes {
            creation_presets()?
                .into_iter()
                .filter(|c| {
                    matches!(
                        c,
                        NoteGridConfig::ScaleQuantize { .. } | NoteGridConfig::Chord { .. }
                    )
                })
                .map(|config| GridEdit::AddNote {
                    graph,
                    config,
                    position: None,
                })
                .collect()
        } else {
            let target = AbsoluteTarget {
                owner: TargetOwner::Bus(data.master.id),
                parameter: ParameterKey::try_from("volume".to_owned())?.into(),
            };
            vec![
                GridEdit::AddMod {
                    position: None,
                    graph,
                    config: Box::new(ModGridConfig::Transport {
                        source: ModTransportSource::Tempo,
                    }),
                },
                GridEdit::AddMod {
                    position: None,
                    graph,
                    config: Box::new(ModGridConfig::Target {
                        target: ModGridTarget::Absolute(target),
                        combine: ModCombine::Add,
                        amount: TargetRelativeDepth::try_from(0.25)?,
                    }),
                },
            ]
        };
        for edit in edits {
            session
                .nav
                .grids
                .submit(&mut ui, view, edit)
                .map_err(app_error)?;
            Driver::new(&mut ui).settle()?;
        }
        let snapshot = owner.borrow().core.snapshot();
        let nodes = Grid::find(snapshot.document().data(), graph)
            .ok_or("grid")?
            .nodes();
        let (from, to) = (nodes[0].0, nodes[1].0);
        let source = format!("node-{}", from.as_u64());
        let target = format!("node-{}", to.as_u64());
        let bounds = |ui: &Runtime| -> Result<Point, Box<dyn std::error::Error>> {
            let card = ui
                .find_descendant(&host, &target)?
                .ok_or("missing added card")?;
            Ok(ui.bounds(&card)?.ok_or("missing card bounds")?.center())
        };
        let initial = bounds(&ui)?;
        move_card(&mut ui, &host, &target, 64., 24.)?;
        let moved = bounds(&ui)?;
        assert_ne!(initial, moved);
        for (chord, point) in [
            (pert_ui::KeyChord::primary('z'), initial),
            (pert_ui::KeyChord::primary('z').shifted(), moved),
        ] {
            Driver::new(&mut ui).chord(chord, KeyCode::KeyZ)?;
            Driver::new(&mut ui).settle()?;
            let actual = bounds(&ui)?;
            assert!(
                (actual.x() - point.x()).abs() < 0.1 && (actual.y() - point.y()).abs() < 0.1,
                "{actual:?} != {point:?}"
            );
        }
        session
            .nav
            .defaults
            .reset(&mut ui, &root)
            .map_err(app_error)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(
            layouts(owner.borrow().core.snapshot().document().data(), graph).len(),
            2
        );
        let point = |key: &str, port: &str| -> Result<Point, Box<dyn std::error::Error>> {
            GridLab::socket(&ui, &host, key, port)
        };
        let start = point(&source, if notes { "out-notes" } else { "out-out" })?;
        let end = point(&target, if notes { "in-notes" } else { "in-in" })?;
        Driver::new(&mut ui).drag(start, end)?;
        Driver::new(&mut ui).settle()?;
        let edges = || {
            let snapshot = owner.borrow().core.snapshot();
            match Grid::find(snapshot.document().data(), graph) {
                Some(Grid::Notes(g)) => g.edges.iter().map(|e| e.id).collect::<Vec<_>>(),
                Some(Grid::Mod(g)) => g.edges.iter().map(|e| e.id).collect(),
                None => vec![],
            }
        };
        assert_eq!(edges().len(), 1, "{view:?}");
        for (chord, count) in [
            (pert_ui::KeyChord::primary('z'), 0),
            (pert_ui::KeyChord::primary('z').shifted(), 1),
        ] {
            Driver::new(&mut ui).chord(chord, KeyCode::KeyZ)?;
            Driver::new(&mut ui).settle()?;
            assert_eq!(edges().len(), count);
        }
        if notes {
            let revision = owner.borrow().core.snapshot().revision();
            assert!(
                session
                    .nav
                    .grids
                    .submit(
                        &mut ui,
                        view,
                        GridEdit::NoteCable {
                            graph,
                            from: to,
                            to: from,
                            input: NoteInput::Notes,
                            signal: NoteSignal::Notes
                        }
                    )
                    .is_err()
            );
            assert_eq!(owner.borrow().core.snapshot().revision(), revision);
            session
                .nav
                .grids
                .submit(
                    &mut ui,
                    view,
                    GridEdit::Output {
                        graph,
                        output: NoteGridOutput::Node(to),
                    },
                )
                .map_err(app_error)?;
        }
        assert!(
            session
                .nav
                .grids
                .submit(&mut ui, view, GridEdit::Remove { graph, node: from })
                .is_err()
        );
        let edge = edges()[0];
        session
            .nav
            .grids
            .submit(&mut ui, view, GridEdit::Disconnect { graph, edge })
            .map_err(app_error)?;
        assert!(edges().is_empty());
        session
            .nav
            .grids
            .submit(&mut ui, view, GridEdit::Remove { graph, node: from })
            .map_err(app_error)?;
        assert_eq!(
            layouts(owner.borrow().core.snapshot().document().data(), graph).len(),
            1
        );
        Driver::new(&mut ui).chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(
            layouts(owner.borrow().core.snapshot().document().data(), graph).len(),
            2
        );
        Driver::new(&mut ui).chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(edges(), vec![edge]);
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("grid.ptz.zip");
    assert!(matches!(
        owner.borrow().save_native(&path).map_err(app_error)?,
        crate::song::SaveOutcome::Durable
    ));
    let reopened = crate::song::Song::open_native(&path).map_err(app_error)?;
    assert_eq!(
        owner.borrow().core.snapshot().document(),
        reopened.core.snapshot().document()
    );
    Ok(())
}

#[test]
fn removing_one_shared_binding_keeps_history_and_navigation_owner_specific() -> TestResult {
    use super::super::objects::Object;
    let mut lab = GridLab::mount(
        crate::song::Song::open().map_err(app_error)?,
        Viewport::new(1360., 860., 1.)?,
    )?;
    let view = Workspace::Notes;
    lab.open(view)?;
    let nav = &lab.session.nav;
    let ui = &mut lab.ui;
    nav.grids
        .submit(ui, view, GridEdit::CreateNote)
        .map_err(app_error)?;
    let snapshot = lab.owner.borrow().core.snapshot();
    let data = snapshot.document().data();
    let graph = data.note_graphs.last().ok_or("note grid")?.id;
    let mut patterns = data.patterns.iter().filter(|p| p.note_graph.is_none());
    let first = patterns.next().ok_or("first pattern")?.id;
    let second = patterns.next().ok_or("second pattern")?.id;
    for id in [first, second] {
        nav.grids.bind(ui, graph, id, false).map_err(app_error)?;
        assert_eq!(
            nav.objects.current(view)?,
            Some(Object::NoteFx(id, None, graph))
        );
    }
    nav.grids.bind(ui, graph, second, true).map_err(app_error)?;
    assert_eq!(nav.objects.current(view)?, None);
    assert!(
        nav.objects
            .select(Object::NoteFx(second, None, graph))?
            .is_none()
    );
    assert_eq!(nav.objects.current(view)?, None);
    Driver::new(ui).settle()?;
    let tabs = ui.find_descendant(&lab.root, "views")?.ok_or("tabs")?;
    let tab = ui.find(&tabs, &[view.destination().0])?.ok_or("notes")?;
    let prepared = ui.prepare_detach(&tab, NativeWindowOptions::new("Notes")?)?;
    let window = ui.commit_detach(prepared)?;
    assert_ne!(window, ui.primary_window());
    ui.select_window(&ui.primary_window())?;
    nav.show(ui, Editor::Patch, Visit::Open)?;
    Driver::new(ui).chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
    Driver::new(ui).settle()?;
    let snapshot = lab.owner.borrow().core.snapshot();
    assert_eq!(
        snapshot
            .document()
            .data()
            .patterns
            .iter()
            .find(|p| p.id == second)
            .ok_or("pattern")?
            .note_graph,
        Some(graph)
    );
    assert_eq!(nav.objects.current(view)?, None);
    Ok(())
}

#[test]
fn grid_workspaces_keep_pattern_properties_when_binding() -> TestResult {
    // As in a new project, which has no seed until something needs it.
    let mut seedless = crate::song::Song::open()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    seedless.seed = None;
    let GridLab {
        mut ui,
        root: _,
        owner,
        session,
        ..
    } = GridLab::mount(
        crate::song::Song::of(seedless).map_err(app_error)?,
        Viewport::new(1360., 860., 1.)?,
    )?;
    session
        .nav
        .show(&mut ui, Editor::Preview(Workspace::Notes), Visit::Open)?;
    Driver::new(&mut ui).settle()?;
    session
        .nav
        .grids
        .submit(&mut ui, Workspace::Notes, GridEdit::CreateNote)
        .map_err(app_error)?;
    session
        .nav
        .grids
        .submit(&mut ui, Workspace::Notes, GridEdit::CreateNote)
        .map_err(app_error)?;
    let before = owner.borrow().core.snapshot();
    let data = before.document().data();
    let graph = data.note_graphs.last().ok_or("note grid")?.id;
    let pattern = data
        .patterns
        .iter()
        .find(|p| p.note_graph.is_none())
        .ok_or("unbound pattern")?;
    session
        .nav
        .grids
        .bind(&mut ui, graph, pattern.id, false)
        .map_err(app_error)?;
    let seed = || owner.borrow().core.snapshot().document().data().seed;
    let first = seed();
    assert!(first.is_some(), "the grid cannot play without a seed");
    assert_eq!(
        session.nav.objects.current(Workspace::Notes)?,
        Some(super::super::objects::Object::NoteFx(
            pattern.id, None, graph
        ))
    );
    Driver::new(&mut ui).chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(seed(), None, "one step takes both back");
    assert_eq!(
        session.nav.objects.current(Workspace::Notes)?,
        Some(super::super::objects::Object::UnboundGrid(graph))
    );
    Driver::new(&mut ui).chord(pert_ui::KeyChord::primary('z').shifted(), KeyCode::KeyZ)?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(seed(), first);
    assert_eq!(
        session.nav.objects.current(Workspace::Notes)?,
        Some(super::super::objects::Object::NoteFx(
            pattern.id, None, graph
        ))
    );
    assert!(
        session
            .nav
            .grids
            .bind(&mut ui, graph, pattern.id, false)
            .is_err()
    );
    session
        .nav
        .grids
        .bind(&mut ui, graph, pattern.id, true)
        .map_err(app_error)?;
    assert_eq!(
        owner.borrow().core.snapshot().document().data().patterns,
        data.patterns
    );
    Ok(())
}

#[test]
fn grid_workspaces_register_all_mod_presets_and_check_hosted_ports() -> TestResult {
    use perty_project::{
        authoring::{operations::ProjectOperation, presentation::mod_grid},
        graph::GraphEndpoint,
    };
    let mut song = crate::song::Song::connection_lab().map_err(app_error)?;
    song.apply(ProjectOperation::Grid(GridEdit::CreateMod))
        .map_err(app_error)?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let graph = data.mod_grids.last().ok_or("Grid")?.data().id;
    for config in mod_grid::creation_presets(data.master.id)? {
        song.apply(ProjectOperation::Grid(GridEdit::AddMod {
            position: None,
            graph,
            config: Box::new(config),
        }))
        .map_err(app_error)?;
    }
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let Some(Grid::Mod(grid)) = Grid::find(data, graph) else {
        return Err("Missing grid".into());
    };
    assert_eq!(grid.nodes.len(), 11);
    let source = grid
        .nodes
        .iter()
        .find(|n| matches!(n.config, ModGridConfig::Module { .. }))
        .ok_or("LFO")?;
    let target = grid
        .nodes
        .iter()
        .find(|n| matches!(n.config, ModGridConfig::Target { .. }))
        .ok_or("Target")?;
    let connect = |name: &str| -> Result<ProjectOperation, Box<dyn std::error::Error>> {
        Ok(ProjectOperation::Grid(GridEdit::ModCable {
            graph,
            from: GraphEndpoint {
                node: source.id,
                port: name.to_owned().try_into()?,
            },
            to: GraphEndpoint {
                node: target.id,
                port: "in".to_owned().try_into()?,
            },
        }))
    };
    assert!(song.apply(connect("unknown")?).is_err());
    assert_eq!(song.core.snapshot().revision(), snapshot.revision());
    song.apply(connect("out")?).map_err(app_error)?;
    assert!(song.apply(connect("out")?).is_err());
    Ok(())
}

mod arrange;
mod choices;
mod interaction;
mod modulated;
mod picker;
mod playback;
mod scope;
mod written_out;

/// A Script does not compile without the project seed, so the first one brings it.
#[test]
fn a_first_script_sets_the_project_seed() -> TestResult {
    let mut data = crate::song::Song::connection_lab()
        .map_err(app_error)?
        .core
        .snapshot()
        .document()
        .candidate();
    data.seed = None;
    let mut lab = GridLab::mount(
        crate::song::Song::of(data).map_err(app_error)?,
        Viewport::new(1650., 1000., 1.)?,
    )?;
    for (module, seeded) in [("LFO", false), ("Script", true)] {
        let add = lab.ui.find_descendant(&lab.root, "add-module")?;
        let mut driver = Driver::new(&mut lab.ui);
        driver.click(&add.ok_or("add")?)?;
        driver.type_text(module)?;
        driver.key(KeyCode::Enter)?;
        driver.settle()?;
        let snapshot = lab.owner.borrow().core.snapshot();
        assert_eq!(snapshot.document().data().seed.is_some(), seeded);
    }
    Ok(())
}
