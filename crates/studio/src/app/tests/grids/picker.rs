//! Point a Mod Grid at something by name, on its card.
use super::modulated::{constant, grid, project, relative, two_tracks};
use super::*;
use crate::{app::objects::Object, song::Song};
use perty_project::{
    authoring::operations::{ProjectOperation, TrackEdit},
    document::Track,
    identity::{NodeId, TrackId},
};
use serde_json::json;

/// The project of this file has one source, one target and one free audio tap.
const TARGET: u64 = 302;
const TAP: u64 = 401;
/// Longer than the widest button.
const LONG: &str = "Lead with a name that goes on well past the edge of any card in the grid";

impl GridLab {
    fn field(&self, node: u64) -> Result<WidgetId, Box<dyn std::error::Error>> {
        let host = self.host(Workspace::Modulation)?;
        let card = (self.ui.find_descendant(&host, &format!("node-{node}"))?).ok_or("card")?;
        Ok((self.ui.find_descendant(&card, "picker")?).ok_or("picker")?)
    }

    /// What the button says, and whether the card warns that the choice is silent.
    fn chosen(&mut self, node: u64) -> Result<(String, bool), Box<dyn std::error::Error>> {
        let field = self.field(node)?;
        let menu = (self.ui.find_descendant(&field, "menu")?).ok_or("menu")?;
        let silent = self.ui.find_descendant(&field, "refusal")?.is_some();
        let driver = Driver::new(&mut self.ui);
        let trigger = driver.exposed_part(&menu, "trigger")?;
        let name = driver.semantics(&trigger)?.name.ok_or("caption")?;
        Ok((name, silent))
    }

    /// Opens the menu and follows `path`, given as submenu keys, to the row `label`.
    /// Returns the names of the rows on the last level.
    fn pick(
        &mut self,
        node: u64,
        path: &[&str],
        label: &str,
    ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let field = self.field(node)?;
        let menu = (self.ui.find_descendant(&field, "menu")?).ok_or("menu")?;
        let mut driver = Driver::new(&mut self.ui);
        let trigger = driver.exposed_part(&menu, "trigger")?;
        driver.click(&trigger)?;
        driver.settle()?;
        let mut level = menu;
        for key in path {
            let items = driver.exposed_part(&level, "items")?;
            let (key, row) = key.split_once('=').ok_or("key=label")?;
            let index = (driver.semantics(&items)?.items.iter())
                .position(|item| item.name.as_deref() == Some(row))
                .ok_or_else(|| format!("no row {row}"))?;
            driver.click_item(&items, index)?;
            driver.settle()?;
            level = driver.exposed_part(&level, &format!("submenu/{key}"))?;
        }
        let items = driver.exposed_part(&level, "items")?;
        let rows: Vec<_> = (driver.semantics(&items)?.items.into_iter())
            .filter_map(|item| item.name)
            .collect();
        let index = (rows.iter().position(|row| row == label)).ok_or("no such choice")?;
        driver.click_item(&items, index)?;
        driver.settle()?;
        Ok(rows)
    }

    fn points_at(
        &self,
        node: u64,
        path: &str,
    ) -> Result<serde_json::Value, crate::document::Error> {
        Ok(self.owner.borrow().module_values(NodeId::try_from(node)?)?[path].clone())
    }
}

#[test]
fn a_target_and_a_tap_are_chosen_by_name() -> TestResult {
    let mut motion = grid(300, &[], &[constant(1.)], relative("volume"), -1.);
    let listen = json!({"track_source_channel":{"track":"28","position":"post_fader"}});
    motion["nodes"]
        .as_array_mut()
        .ok_or("nodes")?
        .push(json!({"id":TAP.to_string(),
        "description":"","config":{"audio_tap":{"source":listen}}}));
    let mut source = project(&[motion]).map_err(app_error)?;
    two_tracks(&mut source, false).map_err(app_error)?;
    let song = Song::of(serde_json::from_value(source)?).map_err(app_error)?;
    let mut lab = GridLab::mount(song, Viewport::new(1920., 1080., 1.)?)?;
    lab.open(Workspace::Modulation)?;

    assert_eq!(lab.chosen(TARGET)?, ("This track → Volume".into(), true));
    assert_eq!(
        lab.chosen(TAP)?,
        ("Imported track → After fader".into(), false)
    );

    let rows = lab.pick(TARGET, &["master=Master"], "Volume")?;
    assert_eq!(
        rows,
        ["Volume"],
        "the renderer moves nothing else on the master"
    );
    assert_eq!(lab.chosen(TARGET)?, ("Master → Volume".into(), false));
    assert_eq!(
        lab.points_at(TARGET, "/target").map_err(app_error)?,
        json!({"absolute":{"owner":{"bus":"3"},"parameter":{"native":"volume"}}})
    );

    let track = ["tracks=Tracks", "id-600=Second"];
    let _rows = lab.pick(TARGET, &track, "Pan")?;
    assert_eq!(lab.chosen(TARGET)?, ("Track Second → Pan".into(), false));

    let _rows = lab.pick(TAP, &["master=Master"], "Before effects")?;
    assert_eq!(lab.chosen(TAP)?, ("Master → Before effects".into(), false));

    // Each choice is one step back.
    let undo = |lab: &mut GridLab| -> TestResult {
        let mut driver = Driver::new(&mut lab.ui);
        driver.chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
        driver.settle()?;
        Ok(())
    };
    undo(&mut lab)?;
    assert_eq!(lab.chosen(TAP)?.0, "Imported track → After fader");
    assert_eq!(lab.chosen(TARGET)?.0, "Track Second → Pan");

    // An edit in another view shows at once.
    let id = TrackId::try_from(600)?;
    let snapshot = lab.owner.borrow().core.snapshot();
    let mut metadata = (snapshot.document().data().tracks.iter())
        .find_map(|track| match track {
            Track::Instrument(track) if track.id == id => Some(track.metadata.clone()),
            _ => None,
        })
        .ok_or("track")?;
    metadata.name = LONG.into();
    lab.owner
        .borrow_mut()
        .apply(ProjectOperation::Track(TrackEdit::SetMetadata {
            track: id,
            metadata,
        }))
        .map_err(app_error)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(lab.chosen(TARGET)?.0, "Lead with a name that g… → Pan");
    let field = lab.field(TARGET)?;
    let width = (lab.ui.bounds(&field)?).ok_or("bounds")?.width();
    assert!(width <= 240., "a long name stretches the card to {width}");
    undo(&mut lab)?;
    undo(&mut lab)?;
    assert_eq!(lab.chosen(TARGET)?, ("Master → Volume".into(), false));

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("picker.ptz.zip");
    let _saved = lab.owner.borrow().save_native(&path).map_err(app_error)?;
    let reopened = Song::open_native(&path).map_err(app_error)?;
    assert_eq!(
        lab.owner.borrow().core.snapshot().document(),
        reopened.core.snapshot().document()
    );
    Ok(())
}

#[test]
fn a_target_names_its_tracks_and_shows_them_in_the_mixer() -> TestResult {
    let motion = grid(
        300,
        &["28", "600"],
        &[constant(1.)],
        relative("volume"),
        -1.,
    );
    let mut source = project(&[motion]).map_err(app_error)?;
    two_tracks(&mut source, false).map_err(app_error)?;
    let song = Song::of(serde_json::from_value(source)?).map_err(app_error)?;
    // Too narrow for every strip, so the Mixer has to scroll.
    let mut lab = GridLab::mount(song, Viewport::new(500., 900., 1.)?)?;
    lab.open(Workspace::Modulation)?;

    assert_eq!(lab.tracks()?.as_deref(), Some("Imported track, Second"));
    lab.listed()?;
    lab.show(Some(1))?;
    lab.shows(600, "track-600")?;

    lab.open(Workspace::Modulation)?;
    let _rows = lab.pick(TARGET, &["tracks=Tracks", "id-28=Imported track"], "Pan")?;
    assert_eq!(lab.tracks()?.as_deref(), Some("Imported track"));
    lab.show(None)?;
    lab.shows(28, "track-28")?;

    lab.open(Workspace::Modulation)?;
    let _rows = lab.pick(TARGET, &["master=Master"], "Volume")?;
    lab.listed()?;
    lab.show(None)?;
    lab.shows(0, "master")?;

    // The strip's Mix page leads back to the grid.
    let mix = (lab.ui.find_descendant(&lab.root, "mix")?).ok_or("mix")?;
    let stripe = (lab.ui.find_descendant(&mix, "stripe-right")?).ok_or("stripe")?;
    let bounds = (lab.ui.bounds(&stripe)?).ok_or("bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(bounds.x() + 12., bounds.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    let list = (lab.ui.find_descendant(&mix, "mod-grids")?).ok_or("list")?;
    let grid = lab
        .owner
        .borrow()
        .core
        .snapshot()
        .document()
        .data()
        .mod_grids[0]
        .data()
        .id;
    let key = format!("grid-{}", grid.as_u64());
    let button = (lab.ui.find_descendant(&list, &key)?).ok_or("grid")?;
    Driver::new(&mut lab.ui).click(&button)?;
    Driver::new(&mut lab.ui).settle()?;
    // The master has no track of its own, so the grid opens at its first one.
    let expected = Editor::Object(Object::Modulation(grid, Some(TrackId::try_from(28)?)));
    let current = lab.session.nav.history.current();
    assert_eq!(*current.get()?.ok_or("visit")?.value(), expected);
    let back = lab.session.nav.history.back()?.ok_or("back")?;
    assert_eq!(*back.value(), Editor::Object(Object::Master));
    Ok(())
}

impl GridLab {
    /// The line that names the tracks of a target on this track.
    fn tracks(&mut self) -> Result<Option<String>, Box<dyn std::error::Error>> {
        let field = self.field(TARGET)?;
        let Some(line) = self.ui.find_descendant(&field, "tracks")? else {
            return Ok(None);
        };
        let text = (self.ui.find_descendant(&line, "track-names")?).ok_or("text")?;
        Ok(Driver::new(&mut self.ui).semantics(&text)?.name)
    }

    /// The strips whose Mix page lists the grid are those that its target names.
    fn listed(&mut self) -> TestResult {
        use crate::app::roll::inspector::grids;
        use perty_render::owned_patch::MixChannel;
        let snapshot = self.owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        let name = |track: &perty_project::document::Track| match track {
            perty_project::document::Track::Instrument(t) => t.metadata.name.clone(),
            perty_project::document::Track::Automation(t) => t.metadata.name.clone(),
        };
        let tracks = (data.tracks.iter()).map(|t| (MixChannel::Track(t.id()), name(t)));
        let returns =
            (data.returns.iter()).map(|b| (MixChannel::Return(b.id), b.metadata.name.clone()));
        let master = [(MixChannel::Master, "Master".to_owned())];
        let names: Vec<_> = (tracks.chain(returns).chain(master))
            .filter(|(channel, _)| grids(&snapshot, *channel).count() == 1)
            .map(|(_, name)| name)
            .collect();
        assert_eq!(self.tracks()?, Some(names.join(", ")));
        Ok(())
    }

    /// Clicks the Mixer button, and then a row when it lists several tracks.
    fn show(&mut self, row: Option<usize>) -> TestResult {
        let field = self.field(TARGET)?;
        let button = (self.ui.find_descendant(&field, "mixer")?).ok_or("mixer button")?;
        let mut driver = Driver::new(&mut self.ui);
        if let Some(row) = row {
            let trigger = driver.exposed_part(&button, "trigger")?;
            driver.click(&trigger)?;
            driver.settle()?;
            let items = driver.exposed_part(&button, "items")?;
            driver.click_item(&items, row)?;
        } else {
            driver.click(&button)?;
        }
        driver.settle()?;
        Ok(())
    }

    /// The Mixer has the track selected and the strip inside the window.
    fn shows(&self, track: u64, strip: &str) -> TestResult {
        let selected = self.session.nav.objects.current(Workspace::Mixer)?;
        let expected = if strip == "master" {
            Object::Master
        } else {
            Object::Track(TrackId::try_from(track)?)
        };
        assert_eq!(selected, Some(expected));
        let mix = (self.ui.find_descendant(&self.root, "mix")?).ok_or("mix")?;
        let area = (self.ui.bounds(&mix)?).ok_or("mix bounds")?;
        let strip = (self.ui.find_descendant(&mix, strip)?).ok_or("strip")?;
        let strip = (self.ui.bounds(&strip)?).ok_or("strip bounds")?;
        assert!(strip.x() >= area.x() - 1.);
        assert!(strip.x() + strip.width() <= area.x() + area.width() + 1.);
        Ok(())
    }
}

/// An undo that a view cannot show leaves the selected grid on its canvas.
#[test]
fn a_failed_undo_keeps_the_new_grid_open() -> TestResult {
    use crate::app::shell::views::FAIL_NEXT;
    let song = Song::connection_lab().map_err(app_error)?;
    let mut lab = GridLab::mount(song, Viewport::new(1480., 900., 1.)?)?;
    lab.open(Workspace::Modulation)?;
    let host = lab.host(Workspace::Modulation)?;
    let create = (lab.ui.find_descendant(&host, "new-grid")?).ok_or("new grid")?;
    Driver::new(&mut lab.ui).click(&create)?;
    Driver::new(&mut lab.ui).settle()?;
    let made = lab.session.nav.objects.current(Workspace::Modulation)?;
    assert!(made.is_some());
    // This tool exists only for a grid that is shown.
    let shown = |lab: &GridLab| -> Result<bool, Box<dyn std::error::Error>> {
        let host = lab.host(Workspace::Modulation)?;
        Ok(lab.ui.find_descendant(&host, "scope")?.is_some())
    };
    assert!(shown(&lab)?);
    FAIL_NEXT.set(true);
    let mut driver = Driver::new(&mut lab.ui);
    driver.chord(pert_ui::KeyChord::primary('z'), KeyCode::KeyZ)?;
    driver.settle()?;
    assert!(!FAIL_NEXT.get(), "nothing was projected");
    assert_eq!(
        lab.session.nav.objects.current(Workspace::Modulation)?,
        made
    );
    assert!(shown(&lab)?);
    Ok(())
}
