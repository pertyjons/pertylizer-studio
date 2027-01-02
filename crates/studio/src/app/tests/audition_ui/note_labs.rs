use super::*;
use crate::app::{
    objects::Object,
    preview::Workspace,
    workspace::{Editor, Visit},
};

#[test]
fn play_from_bound_patterns_and_return_to_the_same_graph() -> TestResult {
    for song in [Song::note_grid_lab(), Song::note_fx_lab()] {
        let mut lab = Lab::mount(song.map_err(app_error)?)?;
        let snap = lab.snapshot();
        let (pattern, graph) = snap
            .document()
            .data()
            .patterns
            .iter()
            .find_map(|p| p.note_graph.map(|g| (p.id, g)))
            .ok_or("Missing graph")?;
        lab.session.nav.show(
            &mut lab.ui,
            Editor::Object(Object::Pattern(pattern)),
            Visit::Open,
        )?;
        Driver::new(&mut lab.ui).settle()?;
        let tabs = lab.ui.find_descendant(&lab.root, "views")?.ok_or("tabs")?;
        let fx = Object::NoteFx(pattern, None, graph);
        for (view, expected) in [
            (Workspace::Patterns, fx),
            (Workspace::Notes, Object::Pattern(pattern)),
            (Workspace::Patterns, fx),
        ] {
            let tab = lab.ui.find(&tabs, &[view.destination().0])?.ok_or("tab")?;
            let link = lab
                .ui
                .find_descendant(&tab, "related-object")?
                .ok_or("link")?;
            unfold(&mut lab.ui, &link)?;
            lab.ui.focus(&link)?;
            Driver::new(&mut lab.ui).key(KeyCode::Enter)?;
            Driver::new(&mut lab.ui).settle()?;
            assert_eq!(
                *lab.session
                    .nav
                    .history
                    .current()
                    .get()?
                    .ok_or("visit")?
                    .value(),
                Editor::Object(expected)
            );
        }
        lab.click("play")?;
        lab.wait("Playing arrangement")?;
        lab.click("stop")?;
        lab.wait("Preview stopped")?;
    }
    Ok(())
}

/// The bundled Scripts use every name and output that a Script can have.
#[test]
fn the_script_examples_play_all_of_their_scripts() -> TestResult {
    for name in ["YAMS Script Demo", "YAMS Script Lab"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/examples/native-projects")
            .join(format!("{name}.ptz.zip"));
        let mut lab = Lab::mount(Song::open_native(&path).map_err(app_error)?)?;
        let snap = lab.snapshot();
        lab.click("play")?;
        lab.wait("Playing arrangement")?;
        let missing = perty_render::owned_patch::jobs::inspect_arrangement(
            &snap,
            perty_core::units::DeviceSampleRate::DVD_QUALITY,
        )?;
        assert_eq!(missing, None, "{name}");
        assert_eq!(lab.snapshot().revision(), snap.revision());
    }
    Ok(())
}

fn choose(lab: &mut Lab, tab: &WidgetId, index: usize) -> TestResult {
    let select = lab.ui.find_descendant(tab, "music-graph")?.ok_or("graph")?;
    unfold(&mut lab.ui, &select)?;
    lab.ui.reveal(&select)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.settle()?;
    let control = driver.exposed_part(&select, "control")?;
    let options = driver.exposed_part(&select, "options")?;
    driver.click(&control)?;
    driver.click_item(&options, index)?;
    driver.settle()?;
    Ok(())
}

/// What the Patterns menu of the Note Grid view offers for the pattern.
fn offered(lab: &mut Lab, pattern: perty_project::identity::PatternId) -> Result<String, String> {
    let mut read = || -> Result<Option<String>, Box<dyn std::error::Error>> {
        let menu = lab.ui.find_descendant(&lab.root, "pattern-bindings")?;
        let menu = menu.ok_or("Patterns menu")?;
        let mut driver = Driver::new(&mut lab.ui);
        let trigger = driver.exposed_part(&menu, "trigger")?;
        driver.click(&trigger)?;
        let items = driver.exposed_part(&menu, "items")?;
        let rows = driver.semantics(&items)?.items;
        driver.key(KeyCode::Escape)?;
        driver.settle()?;
        let end = format!("· {}", pattern.as_u64());
        Ok(rows
            .into_iter()
            .filter_map(|row| row.name)
            .find(|name| name.ends_with(&end)))
    };
    read().map_err(|e| e.to_string())?.ok_or("no row".into())
}

/// The Note Grid view lists who uses its grid. When the pattern that it shows no longer
/// does, but another one does, nothing is selected there and no grid is left on show.
#[test]
fn the_note_grid_view_follows_bindings_in_the_inspector() -> TestResult {
    let mut lab = Lab::mount(Song::note_fx_lab().map_err(app_error)?)?;
    let snapshot = lab.snapshot();
    let patterns = &snapshot.document().data().patterns;
    let owner = patterns
        .iter()
        .find_map(|p| p.note_graph.map(|graph| (p.id, graph)));
    let (owner, graph) = owner.ok_or("bound pattern")?;
    let free = patterns
        .iter()
        .find(|p| p.note_graph.is_none())
        .ok_or("free pattern")?
        .id;
    let nav = lab.session.nav.clone();
    let editor = |object| Editor::Object(object);
    nav.show(
        &mut lab.ui,
        editor(Object::NoteFx(owner, None, graph)),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(offered(&mut lab, free)?.starts_with("Bind"));
    nav.show(&mut lab.ui, editor(Object::Pattern(free)), Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    let tabs = lab.ui.find_descendant(&lab.root, "views")?.ok_or("tabs")?;
    let tab = lab.ui.find(&tabs, &[Workspace::Patterns.destination().0])?;
    let tab = tab.ok_or("patterns")?;
    show_inspector(&mut lab, &tab)?;
    let grids = &snapshot.document().data().note_graphs;
    let row = grids.iter().position(|g| g.id == graph).ok_or("grid")? + 1;
    choose(&mut lab, &tab, row)?;
    lab.ui
        .reveal_child(&tabs, Workspace::Notes.destination().0)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(offered(&mut lab, free)?.starts_with("Unbind"));

    nav.show(&mut lab.ui, editor(Object::Pattern(owner)), Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    choose(&mut lab, &tab, 0)?;
    assert_eq!(nav.objects.current(Workspace::Notes)?, None);
    let shown = lab.ui.find_descendant(&lab.root, "pattern-bindings")?;
    assert!(shown.is_none());
    Ok(())
}

fn show_inspector(lab: &mut Lab, tab: &WidgetId) -> TestResult {
    let stripe = lab
        .ui
        .find_descendant(tab, "stripe-right")?
        .ok_or("stripe")?;
    let edge = lab.ui.bounds(&stripe)?.ok_or("stripe bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(edge.x() + 12., edge.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

/// Binds, changes, opens and unbinds a grid in the Inspector while the loop plays.
#[test]
fn the_inspector_binds_note_grids_of_patterns_and_notes_as_the_loop_plays() -> TestResult {
    let song = Song::note_fx_lab().map_err(app_error)?;
    let mut data = song.core.snapshot().document().candidate();
    data.seed = perty_project::values::ProjectSeed::DEFAULT;
    let at = (data.patterns.iter())
        .position(|p| p.note_graph.is_some() && p.automation.is_empty() && p.node_slots.is_empty())
        .ok_or("pattern")?;
    for pattern in &mut data.patterns {
        pattern.note_graph = None;
        pattern.notes.iter_mut().for_each(|n| n.note_graph = None);
    }
    let pattern = data.patterns[at].id;
    let grids: Vec<_> = data.note_graphs.iter().map(|g| g.id).collect();
    let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
    let start = lab.snapshot();
    let nav = lab.session.nav.clone();
    let editor = Editor::Object(Object::Pattern(pattern));
    nav.show(&mut lab.ui, editor, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    let tabs = lab.ui.find_descendant(&lab.root, "views")?.ok_or("tabs")?;
    let tab = lab.ui.find(&tabs, &[Workspace::Patterns.destination().0])?;
    let tab = tab.ok_or("patterns")?;
    show_inspector(&mut lab, &tab)?;
    lab.click("loop-bar")?;
    lab.wait("Loop")?;
    let bound = |lab: &Lab| lab.snapshot().document().data().patterns[at].note_graph;
    let playing = |lab: &Lab| lab.session.audition.looping_pattern();

    choose(&mut lab, &tab, 1)?;
    assert_eq!(bound(&lab), Some(grids[0]));
    choose(&mut lab, &tab, 2)?;
    assert_eq!(bound(&lab), Some(grids[1]));
    assert_eq!(playing(&lab), Some(pattern));
    let open = lab
        .ui
        .find_descendant(&tab, "music-open-graph")?
        .ok_or("open")?;
    lab.ui.reveal(&open)?;
    Driver::new(&mut lab.ui).settle()?;
    Driver::new(&mut lab.ui).click(&open)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(
        nav.objects.current(Workspace::Notes)?,
        Some(Object::NoteFx(pattern, None, grids[1]))
    );
    nav.show(&mut lab.ui, editor, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    choose(&mut lab, &tab, 0)?;
    assert_eq!(bound(&lab), None);
    assert_eq!(playing(&lab), Some(pattern));
    // The Note Grid view knows it, also when it is opened by its tab.
    let views = [Workspace::Notes, Workspace::Patterns];
    lab.ui.reveal_child(&tabs, views[0].destination().0)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(offered(&mut lab, pattern)?.starts_with("Bind"));
    lab.ui.reveal_child(&tabs, views[1].destination().0)?;
    Driver::new(&mut lab.ui).settle()?;
    for _ in 0..3 {
        lab.history(pert_ui::KeyChord::primary('z'))?;
    }
    assert_eq!(lab.snapshot().document(), start.document());
    assert_eq!(playing(&lab), Some(pattern));

    // The same for all notes of the pattern, in one step.
    let roll = lab.ui.find_descendant(&tab, "note-editor")?.ok_or("roll")?;
    lab.ui.focus(&roll)?;
    Driver::new(&mut lab.ui).chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    Driver::new(&mut lab.ui).settle()?;
    let pages = lab.ui.find_descendant(&tab, "music-tabs")?.ok_or("pages")?;
    lab.ui.reveal_child(&pages, "expression")?;
    Driver::new(&mut lab.ui).settle()?;
    choose(&mut lab, &tab, 1)?;
    let snapshot = lab.snapshot();
    let edited = &snapshot.document().data().patterns[at];
    assert!(edited.notes.iter().all(|n| n.note_graph == Some(grids[0])));
    assert_eq!(edited.note_graph, None);
    assert_eq!(playing(&lab), Some(pattern));
    let first = edited.notes[0].id;
    let open = lab
        .ui
        .find_descendant(&tab, "music-open-graph")?
        .ok_or("open")?;
    lab.ui.reveal(&open)?;
    Driver::new(&mut lab.ui).settle()?;
    Driver::new(&mut lab.ui).click(&open)?;
    Driver::new(&mut lab.ui).settle()?;
    let own = Object::NoteFx(pattern, Some(first), grids[0]);
    assert_eq!(nav.objects.current(Workspace::Notes)?, Some(own));
    nav.show(&mut lab.ui, editor, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document(), start.document());
    Ok(())
}
