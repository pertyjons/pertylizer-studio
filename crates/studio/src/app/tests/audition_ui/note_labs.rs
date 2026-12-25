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

#[test]
fn original_demos_report_unsupported_playback() -> TestResult {
    for (name, reason) in [
        ("Chrome & Graph Teaching Demo", "play the same instrument"),
        (
            "Expression & Note-Processor Demo",
            "explicit authored project seed",
        ),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/examples/native-projects")
            .join(format!("{name}.ptz.zip"));
        let mut lab = Lab::mount(Song::open_native(&path).map_err(app_error)?)?;
        let snap = lab.snapshot();
        lab.click("play")?;
        lab.wait(reason)?;
        assert!(!lab.session.audition.playing_arrangement());
        assert_eq!(lab.snapshot().revision(), snap.revision());
    }
    Ok(())
}
