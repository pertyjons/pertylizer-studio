//! Choose where a Mod Grid runs from its toolbar and hear the choice.
use super::modulated::{constant, grid, project, relative, render, two_tracks};
use super::*;
use crate::{
    app::objects::Object,
    song::{SaveOutcome, Song},
};
use perty_project::{
    identity::{GraphId, TrackId},
    mod_grid::ModGridScope,
};

impl GridLab {
    /// Picks one row of the Scope menu.
    fn scope(&mut self, row: &str) -> TestResult {
        let host = self.host(Workspace::Modulation)?;
        let menu = (self.ui.find_descendant(&host, "scope")?).ok_or("scope menu")?;
        let mut driver = Driver::new(&mut self.ui);
        let trigger = driver.exposed_part(&menu, "trigger")?;
        driver.click(&trigger)?;
        let items = driver.exposed_part(&menu, "items")?;
        let index = (driver.semantics(&items)?.items.iter())
            .position(|item| item.name.as_deref() == Some(row))
            .ok_or("scope row")?;
        driver.click_item(&items, index)?;
        driver.settle()?;
        Ok(())
    }
    fn undo(&mut self, chord: pert_ui::KeyChord) -> TestResult {
        let mut driver = Driver::new(&mut self.ui);
        driver.chord(chord, KeyCode::KeyZ)?;
        driver.settle()?;
        Ok(())
    }
}

#[test]
fn the_scope_menu_lists_tracks_as_they_are_added() -> TestResult {
    let motion = grid(300, &[], &[constant(1.)], relative("volume"), -1.);
    let mut source = project(&[motion]).map_err(app_error)?;
    two_tracks(&mut source, false).map_err(app_error)?;
    let song = Song::of(serde_json::from_value(source)?).map_err(app_error)?;
    let mut lab = GridLab::mount(song, Viewport::new(1920., 1080., 1.)?)?;
    lab.open(Workspace::Modulation)?;
    for button in ["arrangement-add-instrument", "add-track"] {
        lab.open(Workspace::Arrangement)?;
        let button = (lab.ui.find_descendant(&lab.root, button)?).ok_or("button")?;
        Driver::new(&mut lab.ui).click(&button)?;
        Driver::new(&mut lab.ui).settle()?;
        let (name, id) = {
            let snapshot = lab.owner.borrow().core.snapshot();
            let track = snapshot.document().data().tracks.last().ok_or("track")?;
            let perty_project::document::Track::Instrument(track) = track else {
                return Err("instrument track".into());
            };
            (track.metadata.name.clone(), track.id)
        };
        lab.open(Workspace::Modulation)?;
        lab.scope(&name)?;
        let snapshot = lab.owner.borrow().core.snapshot();
        let grid = snapshot.document().data().mod_grids[0].data();
        assert!(grid.assigned_tracks.contains(&id), "{name}");
        lab.undo(pert_ui::KeyChord::primary('z'))?;
        // The next track gets another name than this one.
        lab.undo(pert_ui::KeyChord::primary('z'))?;
    }
    Ok(())
}

#[test]
fn a_grid_moves_between_the_project_and_its_tracks() -> TestResult {
    let motion = grid(300, &[], &[constant(1.)], relative("volume"), -1.);
    let mut source = project(&[motion]).map_err(app_error)?;
    two_tracks(&mut source, false).map_err(app_error)?;
    let song = Song::of(serde_json::from_value(source)?).map_err(app_error)?;
    let mut lab = GridLab::mount(song, Viewport::new(1920., 1080., 1.)?)?;
    let view = Workspace::Modulation;
    lab.open(view)?;
    let graph = GraphId::try_from(300)?;
    let (first, second) = (TrackId::try_from(28)?, TrackId::try_from(600)?);
    let check = |lab: &GridLab, scope, tracks: &[TrackId]| -> TestResult {
        let snapshot = lab.owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        assert_eq!(data.mod_grids[0].data().scope, scope);
        assert_eq!(data.mod_grids[0].data().assigned_tracks, tracks);
        // The same grid stays open whichever tracks it has.
        let shown = lab.session.nav.objects.current(view)?;
        assert_eq!(shown.and_then(Object::grid), Some(graph));
        Ok(())
    };
    let heard = |lab: &GridLab| -> Result<f32, Box<dyn std::error::Error>> {
        let snapshot = lab.owner.borrow().core.snapshot();
        let audio =
            render(serde_json::to_value(snapshot.document().candidate())?).map_err(app_error)?;
        Ok(audio.iter().map(|v| v * v).sum::<f32>().sqrt())
    };

    check(&lab, ModGridScope::Global, &[])?;
    // A track target does nothing without a track.
    let still = heard(&lab)?;
    lab.scope("Second")?;
    check(&lab, ModGridScope::Track, &[second])?;
    let one = heard(&lab)?;
    assert!((still - one).abs() > 1e-3);
    lab.scope("Imported track")?;
    check(&lab, ModGridScope::Track, &[second, first])?;
    assert!(heard(&lab)? < one * 0.5);
    lab.scope("Second")?;
    check(&lab, ModGridScope::Track, &[first])?;
    lab.scope("Global")?;
    check(&lab, ModGridScope::Global, &[])?;

    let undo = pert_ui::KeyChord::primary('z');
    lab.undo(undo)?;
    check(&lab, ModGridScope::Track, &[first])?;
    lab.undo(undo)?;
    check(&lab, ModGridScope::Track, &[second, first])?;
    lab.undo(undo.shifted())?;
    check(&lab, ModGridScope::Track, &[first])?;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("scope.ptz.zip");
    assert!(matches!(
        lab.owner.borrow().save_native(&path).map_err(app_error)?,
        SaveOutcome::Durable
    ));
    let reopened = Song::open_native(&path).map_err(app_error)?;
    assert_eq!(
        lab.owner.borrow().core.snapshot().document(),
        reopened.core.snapshot().document()
    );
    Ok(())
}
