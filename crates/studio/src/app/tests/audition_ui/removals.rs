//! Removing tracks, patterns, instruments, samples and sample maps by hand.
use super::*;
use crate::app::{
    arrangement,
    context::Instruments,
    objects::Object,
    patch::canvas::creation::wet,
    preview::Workspace,
    workspace::{Editor, Visit},
};
use crate::components::status::Place;
use perty_project::{
    authoring::operations::{EditorEdit, GraphTarget, GridEdit, NodeDraft, ProjectOperation as Op},
    document::Track,
    editor::VoiceLaneIndex,
    graph::NodeDefinition,
    identity::{InstrumentId, TrackId},
    mod_grid::ModGridScope,
    timeline::Placement,
};

type Checked<T> = Result<T, Box<dyn std::error::Error>>;

fn show(lab: &mut Lab, editor: Editor) -> TestResult {
    lab.session.nav.show(&mut lab.ui, editor, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn wide(song: Song) -> Checked<Lab> {
    let mut lab = Lab::mount(song)?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(lab)
}

fn undo(lab: &mut Lab) -> TestResult {
    lab.history(pert_ui::KeyChord::primary('z'))
}

fn redo(lab: &mut Lab) -> TestResult {
    lab.history(pert_ui::KeyChord::primary('z').shifted())
}

/// What a status line says.
fn said(lab: &Lab, key: &str) -> Checked<String> {
    let line = (lab.ui.find_descendant(&lab.root, key)?).ok_or("status line")?;
    let below = lab.ui.inspect().components;
    let id = ui_pilot::inspect(&lab.ui, &line)?.id;
    let mut inside = std::collections::BTreeSet::from([id]);
    let mut text = String::new();
    for component in &below {
        if component.id == id || component.parent.is_some_and(|p| inside.contains(&p)) {
            inside.insert(component.id);
            let semantics = component.details.semantics.as_ref();
            if let Some(name) = semantics.and_then(|s| s.name.clone()) {
                text.push_str(&name);
            }
        }
    }
    Ok(text)
}

/// A song whose two tracks each play a clip, with a Mod Grid that runs for both.
fn placed() -> Checked<(Lab, [TrackId; 2])> {
    let mut lab = wide(arrangement::lab().map_err(app_error)?)?;
    show(&mut lab, Editor::Preview(Workspace::Arrangement))?;
    let timeline = (lab.ui.find_descendant(&lab.root, "timeline")?).ok_or("timeline")?;
    let rect = lab.ui.bounds(&timeline)?.ok_or("bounds")?;
    for row in [0.5, 1.5] {
        let height = (rect.height() - arrangement::TOP) / 2.;
        let at = Point::new(
            rect.x() + arrangement::LEFT + 10.,
            rect.y() + arrangement::TOP + row * height,
        )?;
        Driver::new(&mut lab.ui).click_at(at)?;
        Driver::new(&mut lab.ui).settle()?;
    }
    let data = lab.snapshot().document().candidate();
    assert_eq!(data.placements.len(), 2);
    let tracks = [data.tracks[0].id(), data.tracks[1].id()];
    let owner = lab.session.owner.clone();
    let apply = |op| owner.borrow_mut().apply(op).map_err(app_error);
    apply(Op::Grid(GridEdit::CreateMod))?;
    let graph = lab.snapshot().document().data().mod_grids[0].data().id;
    apply(Op::Grid(GridEdit::Scope {
        graph,
        scope: ModGridScope::Track,
        tracks: tracks.to_vec(),
    }))?;
    Driver::new(&mut lab.ui).settle()?;
    Ok((lab, tracks))
}

#[test]
fn a_track_goes_with_its_clips_and_leaves_the_mod_grid_and_the_patterns() -> TestResult {
    let (mut lab, [first, second]) = placed()?;
    let remove = (lab.ui.find_descendant(&lab.root, "remove-track")?).ok_or("button")?;
    assert!(Driver::new(&mut lab.ui).semantics(&remove)?.disabled);
    // Muting the second track chooses it, until a clip is clicked again.
    let timeline = (lab.ui.find_descendant(&lab.root, "timeline")?).ok_or("timeline")?;
    let rect = lab.ui.bounds(&timeline)?.ok_or("bounds")?;
    let (left, top) = (arrangement::LEFT, arrangement::TOP);
    let below = top + (rect.height() - top) / 2.;
    for (x, y, disabled) in [
        (left - 18., below + 12., false),
        (left + 10., top + 12., true),
        (30., top + 12., false),
    ] {
        let at = Point::new(rect.x() + x, rect.y() + y)?;
        Driver::new(&mut lab.ui).click_at(at)?;
        Driver::new(&mut lab.ui).settle()?;
        let button = Driver::new(&mut lab.ui).semantics(&remove)?;
        assert_eq!(button.disabled, disabled, "at {x}, {y}");
    }
    let before = lab.snapshot();
    assert_eq!(lab.session.nav.objects.track().get()?, Some(first));
    lab.click("remove-track")?;
    let after = lab.snapshot();
    let data = after.document().data();
    assert_eq!(data.tracks.len(), 1);
    assert!(data.placements.iter().all(|clip| clip.track() == second));
    assert_eq!(data.placements.len(), 1);
    assert_eq!(data.mod_grids[0].data().assigned_tracks, [second]);
    assert_eq!(data.patterns, before.document().data().patterns);
    assert_eq!(lab.session.nav.objects.track().get()?, None);
    undo(&mut lab)?;
    assert_eq!(lab.snapshot().document().data(), before.document().data());
    redo(&mut lab)?;
    assert_eq!(lab.snapshot().document().data(), data);

    // The Mixer removes the last one, and the song can still be saved and edited.
    show(&mut lab, Editor::Preview(Workspace::Mixer))?;
    lab.session.nav.objects.select(Object::Track(second))?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("remove-strip")?;
    let empty = lab.snapshot();
    let data = empty.document().data();
    assert!(data.tracks.is_empty() && data.placements.is_empty());
    assert!(data.mod_grids[0].data().assigned_tracks.is_empty());
    show(&mut lab, Editor::Preview(Workspace::Arrangement))?;
    lab.click("add-track")?;
    assert_eq!(lab.snapshot().document().data().tracks.len(), 1);
    Ok(())
}

#[test]
fn a_pattern_stays_until_no_clip_plays_it() -> TestResult {
    let (mut lab, [first, second]) = placed()?;
    let before = lab.snapshot();
    let data = before.document().data();
    let Placement::Pattern(clip) = &data.placements[0] else {
        return Err("clip".into());
    };
    let pattern = clip.pattern;
    show(&mut lab, Editor::Preview(Workspace::Patterns))?;
    lab.session.nav.objects.select(Object::Pattern(pattern))?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("patterns-remove-pattern")?;
    assert_eq!(lab.revision(), before.revision());
    // A link leaves the clip selected, and the next edit is about that clip.
    lab.click("link-2")?;
    let objects = &lab.session.nav.objects;
    assert_eq!(
        objects.current(Workspace::Arrangement)?,
        Some(Object::Placement(data.placements[1].id()))
    );
    assert_eq!(objects.jump.get()?, None, "the timeline went to the clip");
    let error = crate::app::removal::pattern(&before, pattern);
    let error = error.err().ok_or("refusal")?.to_string();
    assert_eq!(
        error,
        "This pattern is used by clip on Saw at 001:01, clip on Sine at 001:01 · Change or remove that first"
    );
    for track in [first, second] {
        let ops =
            crate::app::removal::track(&lab.snapshot(), track).map_err(|told| told.to_string())?;
        let views = lab.session.views();
        views.apply(&mut lab.ui, ops).map_err(app_error)?;
    }
    // A note's Tracker voice goes with it.
    let note = (data.patterns.iter().find(|p| p.id == pattern))
        .and_then(|p| p.notes.first())
        .ok_or("note")?;
    let voice = Op::Editor(EditorEdit::SetNoteLane {
        note: note.id,
        lane: Some(VoiceLaneIndex::new(0)),
    });
    (lab.session.owner.borrow_mut().apply(voice)).map_err(app_error)?;
    let unused = lab.snapshot();
    lab.click("patterns-remove-pattern")?;
    let after = lab.snapshot();
    let left = &after.document().data().patterns;
    assert!(left.iter().all(|p| p.id != pattern));
    assert_eq!(left.len() + 1, data.patterns.len());
    assert_eq!(lab.session.nav.objects.pattern()?.get()?, None);
    undo(&mut lab)?;
    assert_eq!(lab.snapshot().document().data(), unused.document().data());
    Ok(())
}

/// The instruments that Patch Editor lists.
fn listed(lab: &Lab) -> Vec<String> {
    let items = lab.session.projection.roster.items.borrow();
    items.iter().map(|item| item.key.clone()).collect()
}

fn choose(lab: &mut Lab, id: InstrumentId) -> TestResult {
    lab.session.projection.choose_instrument(id)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

#[test]
fn an_instrument_goes_once_no_track_plays_it_and_comes_back_with_undo() -> TestResult {
    let mut lab = wide(arrangement::lab().map_err(app_error)?)?;
    let data = lab.snapshot().document().candidate();
    let [saw, sine] = &data.instruments[..] else {
        return Err("two instruments".into());
    };
    show(&mut lab, Editor::Patch)?;
    choose(&mut lab, sine.id)?;
    let before = lab.snapshot();
    lab.click("remove-instrument")?;
    assert_eq!(lab.revision(), before.revision(), "its track plays it");
    let player = (data.tracks.iter())
        .find(|t| matches!(t, Track::Instrument(t) if t.instrument == Some(sine.id)))
        .ok_or("track")?;
    let told = lab.session.projection.action_status.get()?;
    assert_eq!(
        told,
        "This instrument is used by track Sine · Change or remove that first"
    );
    assert_eq!(told.places(), [Place::Track(player.id())]);
    // The link shows the track, and Back leads to the instrument again.
    lab.click("link-1")?;
    let shown = lab.session.nav.history.current().get()?.ok_or("shown")?;
    assert_eq!(shown.value(), &Editor::Preview(Workspace::Arrangement));
    assert_eq!(lab.session.nav.objects.track().get()?, Some(player.id()));
    let button = (lab.ui.find_descendant(&lab.root, "remove-track")?).ok_or("button")?;
    assert!(!Driver::new(&mut lab.ui).semantics(&button)?.disabled);
    show(&mut lab, Editor::Patch)?;
    let ops = crate::app::removal::track(&before, player.id()).map_err(|told| told.to_string())?;
    let views = lab.session.views();
    views.apply(&mut lab.ui, ops).map_err(app_error)?;

    // A pinned instrument loses its pin when it goes.
    lab.click("pin-instrument")?;
    let playable = lab.snapshot();
    lab.click("remove-instrument")?;
    let removed = lab.snapshot();
    assert_eq!(removed.document().data().instruments.len(), 1);
    assert_eq!(listed(&lab), [Instruments::key(saw.id)]);
    assert_eq!(lab.session.instruments.chosen().get()?, Some(saw.id));
    assert_eq!(lab.session.instruments.target().get()?, Some(saw.id));
    assert!(!lab.session.instruments.pinned().get()?);
    lab.latch()?;
    lab.click("keyboard-hold")?;

    undo(&mut lab)?;
    assert_eq!(lab.snapshot().document().data(), playable.document().data());
    assert_eq!(listed(&lab).len(), 2);
    choose(&mut lab, sine.id)?;
    let node = sine.patch.graph.nodes[0].id;
    let slot = format!("slot-{}", Instruments::key(sine.id));
    let slot = (lab.ui.find_descendant(&lab.root, &slot)?).ok_or("slot")?;
    let card = lab
        .ui
        .find_descendant(&slot, &format!("node-{}", node.as_u64()))?;
    assert!(card.is_some(), "the canvas shows its modules again");

    redo(&mut lab)?;
    assert_eq!(lab.snapshot().document().data(), removed.document().data());
    // The last instrument can go as well. Its Studio has nothing to play.
    let rest = removed.document().data().tracks[0].id();
    let ops = crate::app::removal::track(&lab.snapshot(), rest).map_err(|told| told.to_string())?;
    views.apply(&mut lab.ui, ops).map_err(app_error)?;
    lab.click("remove-instrument")?;
    assert!(lab.snapshot().document().data().instruments.is_empty());
    assert_eq!(lab.session.instruments.target().get()?, None);
    assert_eq!(listed(&lab), Vec::<String>::new());
    let button = (lab.ui.find_descendant(&lab.root, "remove-instrument")?).ok_or("button")?;
    assert!(Driver::new(&mut lab.ui).semantics(&button)?.disabled);
    undo(&mut lab)?;
    assert_eq!(lab.session.instruments.target().get()?, Some(saw.id));
    Ok(())
}

#[test]
fn an_added_instrument_is_edited_played_and_taken_back() -> TestResult {
    let mut lab = wide(Song::new_project().map_err(app_error)?)?;
    let first = lab.snapshot().document().data().instruments[0].id;
    show(&mut lab, Editor::Patch)?;
    let before = lab.snapshot();
    lab.click("add-instrument")?;
    let added = lab.snapshot();
    let data = added.document().data();
    let names: Vec<_> = data.instruments.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["Saw", "Saw 2"]);
    assert_eq!(data.tracks.len(), 2);
    let second = data.instruments[1].id;
    let palette = lab.session.projection.clone();
    assert_eq!(palette.action_status.get()?, "Added Saw 2 and its track");
    assert_eq!(listed(&lab).len(), 2);
    assert_eq!(lab.session.instruments.chosen().get()?, Some(second));
    assert_eq!(lab.session.instruments.target().get()?, Some(second));
    let row = palette.roster.tree.selection().active();
    assert_eq!(row.get()?, Some(Instruments::key(second)));
    // Both canvases are there, and the new one is edited like any other.
    let cards = |lab: &Lab, id: InstrumentId| -> Checked<usize> {
        let slot = format!("slot-{}", Instruments::key(id));
        let slot = (lab.ui.find_descendant(&lab.root, &slot)?).ok_or("slot")?;
        let data = lab.snapshot().document().candidate();
        let instance = (data.instruments.iter().find(|i| i.id == id)).ok_or("instrument")?;
        let mut count = 0;
        for node in &instance.patch.graph.nodes {
            let card = format!("node-{}", node.id.as_u64());
            count += usize::from(lab.ui.find_descendant(&slot, &card)?.is_some());
        }
        Ok(count)
    };
    assert_eq!((cards(&lab, first)?, cards(&lab, second)?), (5, 5));
    let node = data.instruments[1].patch.graph.nodes[1].id;
    let module = crate::views::graph::selection_key(node);
    palette.selection.set_active(Some(module))?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("patch-remove-module")?;
    assert_eq!((cards(&lab, first)?, cards(&lab, second)?), (5, 4));
    undo(&mut lab)?;

    undo(&mut lab)?;
    let content = |snapshot: &perty_project::authoring::revision::ProjectSnapshot| {
        let data = snapshot.document().candidate();
        (data.instruments, data.tracks)
    };
    assert_eq!(content(&lab.snapshot()), content(&before));
    assert_eq!(listed(&lab), [Instruments::key(first)]);
    assert_eq!(lab.session.instruments.chosen().get()?, Some(first));
    redo(&mut lab)?;
    assert_eq!(content(&lab.snapshot()), content(&added));
    assert_eq!(cards(&lab, second)?, 5);

    // Arrangement has the button too.
    show(&mut lab, Editor::Preview(Workspace::Arrangement))?;
    lab.click("arrangement-add-instrument")?;
    let data = lab.snapshot().document().candidate();
    assert_eq!(data.instruments[2].name, "Saw 3");
    assert_eq!(cards(&lab, data.instruments[2].id)?, 5);

    // It turns to the new track, and says when a pin keeps the keys on another one.
    lab.click("arrangement-add-instrument")?;
    lab.click("pin-instrument")?;
    lab.click("arrangement-add-instrument")?;
    assert!(said(&lab, "placement-status")?.contains("Added Saw 5 and its track · Another"));
    let timeline = (lab.ui.find_descendant(&lab.root, "timeline")?).ok_or("timeline")?;
    let rect = lab.ui.bounds(&timeline)?.ok_or("bounds")?;
    let first_row = Point::new(
        rect.x() + arrangement::LEFT + 10.,
        rect.y() + arrangement::TOP + 10.,
    )?;
    Driver::new(&mut lab.ui).click_at(first_row)?;
    Driver::new(&mut lab.ui).settle()?;
    let data = lab.snapshot().document().candidate();
    assert_eq!((data.tracks.len(), data.placements.len()), (5, 1));
    assert_ne!(data.placements[0].track(), data.tracks[0].id());
    Ok(())
}

#[test]
fn a_project_without_instruments_gets_one() -> TestResult {
    let mut data = (Song::new_project().map_err(app_error)?.core.snapshot())
        .document()
        .candidate();
    data.tracks.clear();
    data.instruments.clear();
    let mut lab = wide(Song::of(data).map_err(app_error)?)?;
    show(&mut lab, Editor::Patch)?;
    assert_eq!(listed(&lab), Vec::<String>::new());
    lab.click("add-instrument")?;
    let added = lab.snapshot().document().data().instruments[0].id;
    assert_eq!(listed(&lab), [Instruments::key(added)]);
    assert_eq!(lab.session.instruments.target().get()?, Some(added));
    let tree = (lab.ui.find_descendant(&lab.root, "module-tree")?).ok_or("modules")?;
    assert!(!lab.ui.children(&tree)?.is_empty());
    undo(&mut lab)?;
    assert_eq!(lab.session.instruments.target().get()?, None);
    redo(&mut lab)?;
    assert_eq!(listed(&lab), [Instruments::key(added)]);
    Ok(())
}

#[test]
fn a_song_without_what_was_removed_is_saved_and_opened_again() -> TestResult {
    let dir = tempfile::tempdir()?;
    let song = arrangement::lab().map_err(app_error)?;
    let mut lab = Lab::mount_at(song, Some(dir.path().join("less.ptz.zip")))?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    show(&mut lab, Editor::Preview(Workspace::Samples))?;
    lab.click("add-tone")?;
    assert_eq!(lab.snapshot().document().data().sampling.samples().len(), 1);
    lab.click("remove-sample")?;
    let kept = lab.snapshot();
    let sampling = &kept.document().data().sampling;
    assert_eq!(sampling.samples().len(), 1, "a zone plays it");
    let map = sampling.maps()[0].id();
    let sample = sampling.samples()[0].id();
    assert!(
        crate::app::removal::sample(&kept, sample)
            .err()
            .ok_or("refusal")?
            .to_string()
            .starts_with("This sample is used by sample map ")
    );
    assert!(said(&lab, "sample-status")?.contains("Change or remove that first"));
    // The link opens the map, where its zones can be removed.
    lab.click("link-1")?;
    assert!(crate::app::removal::sample_map(&kept, map).is_ok());
    lab.click("remove-sample-map")?;
    let sampling = &lab.snapshot().document().candidate().sampling;
    assert_eq!((sampling.maps().len(), sampling.samples().len()), (0, 1));
    let tabs = (lab.ui.find_descendant(&lab.root, "sample-tabs-map")?).ok_or("tabs")?;
    Driver::new(&mut lab.ui).click_item(&tabs, 0)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("remove-sample")?;
    assert!(
        lab.snapshot()
            .document()
            .data()
            .sampling
            .samples()
            .is_empty()
    );

    let data = lab.snapshot().document().candidate();
    let ops = crate::app::removal::track(&lab.snapshot(), data.tracks[1].id())
        .map_err(|told| told.to_string())?;
    let views = lab.session.views();
    views.apply(&mut lab.ui, ops).map_err(app_error)?;
    show(&mut lab, Editor::Patch)?;
    choose(&mut lab, data.instruments[1].id)?;
    lab.click("remove-instrument")?;
    let saved = lab.snapshot();
    assert_eq!(saved.document().data().instruments.len(), 1);
    crate::test_files::save_and_reopen(&mut lab.ui, &lab.root).map_err(app_error)?;
    let session = lab.commands.session()?;
    let opened = session.owner.borrow().core.snapshot();
    assert_ne!(saved.revision().instance(), opened.revision().instance());
    assert_eq!(saved.document(), opened.document());
    Ok(())
}

/// The Script editor open on a new Script in an instrument that no track plays.
fn scripted() -> Checked<(Lab, InstrumentId)> {
    let mut lab = wide(arrangement::lab().map_err(app_error)?)?;
    let start = lab.snapshot();
    let data = start.document().data();
    let instrument = &data.instruments[1];
    let id = instrument.id;
    let views = lab.session.views();
    let ops =
        crate::app::removal::track(&start, data.tracks[1].id()).map_err(|told| told.to_string())?;
    views.apply(&mut lab.ui, ops).map_err(app_error)?;
    let add = Op::AddNode {
        graph: GraphTarget::Existing(instrument.patch.graph.id),
        draft: NodeDraft {
            description: String::new(),
            factory: wet("script").map_err(app_error)?,
        },
    };
    views.apply(&mut lab.ui, vec![add]).map_err(app_error)?;
    let changed = lab.snapshot();
    let mut nodes = changed.document().data().instruments[1]
        .patch
        .graph
        .nodes
        .iter();
    let node = nodes.find(|n| matches!(n.definition, NodeDefinition::Script(_)));
    let node = node.ok_or("Script")?.id;
    show(&mut lab, Editor::Patch)?;
    choose(&mut lab, id)?;
    let palette = lab.session.projection.clone();
    (palette.editor(&Instruments::key(id)).ok_or("editor")?.edit)(node)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok((lab, id))
}

fn revert_script(lab: &mut Lab) -> TestResult {
    let text = (lab.ui.find_descendant(&lab.root, "session")?).ok_or("session")?;
    let revert = (lab.ui.find_descendant(&text, "revert")?).ok_or("revert")?;
    Driver::new(&mut lab.ui).click(&revert)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

/// Revert closes the editor of a Script that undo took, and lets its instrument go.
#[test]
fn an_instrument_can_go_after_its_script_was_undone() -> TestResult {
    let (mut lab, id) = scripted()?;
    let palette = lab.session.projection.clone();
    undo(&mut lab)?;
    lab.click("remove-instrument")?;
    let said = palette.action_status.get()?;
    assert_eq!(said, "Apply or revert the text in the Script editor first");
    revert_script(&mut lab)?;
    lab.click("remove-instrument")?;
    let after = lab.snapshot();
    let left = &after.document().data().instruments;
    assert!(left.iter().all(|entry| entry.id != id));
    Ok(())
}

/// Text in the Script editor that no edit holds would be lost with its instrument.
#[test]
fn an_instrument_stays_while_its_script_has_unapplied_text() -> TestResult {
    let (mut lab, _) = scripted()?;
    let palette = lab.session.projection.clone();
    let path = ["editor", "script-scroll", "content", "source"];
    let text = (lab.ui.find_descendant(&lab.root, "session")?).ok_or("session")?;
    let source = lab.ui.find(&text, &path)?.ok_or("source")?;
    let applied = lab.session.owner.borrow().unapplied_scripts()?;
    assert_eq!(applied, []);
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&source)?;
    driver.type_text(" ")?;
    driver.settle()?;
    let before = lab.revision();
    lab.click("remove-instrument")?;
    assert_eq!(lab.revision(), before);
    let said = palette.action_status.get()?;
    assert_eq!(said, "Apply or revert the text in the Script editor first");
    revert_script(&mut lab)?;
    lab.click("remove-instrument")?;
    assert_ne!(lab.revision(), before, "{}", palette.action_status.get()?);
    // The closed editor holds nothing that a warning could be about.
    let unapplied = lab.session.owner.borrow().unapplied_scripts()?;
    assert_eq!(unapplied, []);
    Ok(())
}

/// A module goes with its cables from the list of modules, and undo brings both back.
#[test]
fn a_module_goes_with_its_cables() -> TestResult {
    let mut lab = wide(arrangement::lab().map_err(app_error)?)?;
    show(&mut lab, Editor::Patch)?;
    let start = lab.snapshot();
    let graph = &start.document().data().instruments[0].patch.graph;
    let mut nodes = graph.nodes.iter();
    let filter = nodes.find(|n| matches!(n.definition, NodeDefinition::Filter(_)));
    let filter = filter.ok_or("filter")?.id;
    let key = crate::views::graph::selection_key(filter);
    lab.session.projection.selection.set_active(Some(key))?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("patch-remove-module")?;
    let after = lab.snapshot();
    let left = &after.document().data().instruments[0].patch.graph;
    assert_eq!(left.nodes.len() + 1, graph.nodes.len());
    assert!(left.edges.len() < graph.edges.len());
    let mut ends = left.edges.iter().flat_map(|e| [e.from.node, e.to.node]);
    assert!(ends.all(|node| node != filter));
    assert_eq!(lab.session.projection.module()?, None);
    undo(&mut lab)?;
    let back = lab.snapshot();
    assert_eq!(
        back.document().data().instruments,
        start.document().data().instruments
    );
    Ok(())
}
