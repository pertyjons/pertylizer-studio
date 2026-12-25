//! Point a Mod Grid at something by name, on its card.
use super::modulated::{constant, grid, project, relative, two_tracks};
use super::*;
use crate::song::Song;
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
