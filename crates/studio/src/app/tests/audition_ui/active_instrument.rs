//! The transport's instrument selector, its pin and the editors that follow it.
use super::*;
use crate::app::context::Instruments;
use perty_project::{document::Track, identity::InstrumentId};

impl Lab {
    /// Moves the selector down one row with the keyboard.
    fn next_instrument(&mut self) -> TestResult {
        let selector = self
            .ui
            .find_descendant(&self.root, "active-instrument")?
            .ok_or("selector")?;
        let select = self
            .ui
            .find_descendant(&selector, "select")?
            .ok_or("anchor")?;
        self.ui.focus(&select)?;
        let mut driver = Driver::new(&mut self.ui);
        for key in [KeyCode::ArrowDown, KeyCode::ArrowDown, KeyCode::Enter] {
            driver.key(key)?;
            driver.settle()?;
        }
        Ok(())
    }
    fn playing(&self) -> Result<Option<InstrumentId>, RuntimeError> {
        self.session.instruments.target().get()
    }
    /// The instrument that Patch Editor shows.
    fn edited(&self) -> Result<Option<InstrumentId>, RuntimeError> {
        let key = self.session.projection.active.get()?;
        Ok(self.session.instruments.resolve(key.as_deref()))
    }
}

/// A song with its first instrument active, and the next two after it.
fn song() -> Result<(Lab, [InstrumentId; 3]), Box<dyn std::error::Error>> {
    let lab = Lab::mount(Song::open().map_err(app_error)?)?;
    let names = lab.session.instruments.names().get()?;
    let mut ids = names.keys().copied();
    let mut next = || ids.next().ok_or("three instruments");
    let ids = [next()?, next()?, next()?];
    lab.session.projection.choose_instrument(ids[0])?;
    Ok((lab, ids))
}

#[test]
fn the_selector_moves_the_keys_and_patch_editor_together() -> TestResult {
    let (mut lab, [first, second, _]) = song()?;
    let revision = lab.session.owner.borrow().core.snapshot().revision();
    assert_eq!((lab.playing()?, lab.edited()?), (Some(first), Some(first)));
    lab.next_instrument()?;
    assert_eq!(
        (lab.playing()?, lab.edited()?),
        (Some(second), Some(second))
    );
    let after = lab.session.owner.borrow().core.snapshot().revision();
    assert_eq!(after, revision);
    Ok(())
}

#[test]
fn a_pin_separates_playing_from_editing_until_it_is_released() -> TestResult {
    let (mut lab, [first, second, third]) = song()?;
    lab.click("pin-instrument")?;
    // An editor's choice leaves the pinned instrument playing.
    lab.session.projection.choose_instrument(third)?;
    assert_eq!((lab.playing()?, lab.edited()?), (Some(first), Some(third)));
    // The selector moves the pin and leaves the editor.
    lab.next_instrument()?;
    assert!(lab.session.instruments.pinned().get()?);
    assert_eq!((lab.playing()?, lab.edited()?), (Some(second), Some(third)));
    lab.click("pin-instrument")?;
    assert_eq!((lab.playing()?, lab.edited()?), (Some(third), Some(third)));
    Ok(())
}

#[test]
fn choosing_the_open_instrument_keeps_its_module() -> TestResult {
    let (mut lab, [first, second, _]) = song()?;
    let palette = lab.session.projection.clone();
    let modules = palette
        .editor(&Instruments::key(first))
        .ok_or("editor")?
        .modules
        .borrow()
        .clone();
    let module = pert_ui::ListItems::key(&modules, 0).ok_or("module")?;
    palette.selection.set_active(Some(module.clone()))?;
    Driver::new(&mut lab.ui).settle()?;
    let tree = lab
        .ui
        .find_descendant(&lab.root, "instrument-tree")?
        .ok_or("tree")?;
    let category = lab
        .ui
        .children(&tree)?
        .into_iter()
        .find(|id| lab.ui.key(id).is_ok_and(|key| key.starts_with("category-")))
        .ok_or("category")?;
    lab.ui.reveal(&category)?;
    Driver::new(&mut lab.ui).settle()?;
    Driver::new(&mut lab.ui).click(&category)?;
    Driver::new(&mut lab.ui).settle()?;
    let row = palette.roster.tree.selection().active();
    assert_ne!(row.get()?, Some(Instruments::key(first)));
    assert_eq!(
        (lab.edited()?, palette.module()?),
        (Some(first), Some(module.clone()))
    );
    for open in [false, true] {
        if open {
            assert!(palette.open_instrument(first)?);
        } else {
            palette.choose_instrument(first)?;
        }
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(row.get()?, Some(Instruments::key(first)));
        assert_eq!(palette.module()?, Some(module.clone()), "open {open}");
    }
    palette.choose_instrument(second)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(palette.module()?, None);
    Ok(())
}

#[test]
fn a_held_key_keeps_its_instrument_when_the_selector_moves() -> TestResult {
    let (mut lab, [first, second, _]) = song()?;
    lab.press()?;
    let held = |lab: &Lab| lab.session.audition.held().map(|(id, _)| id);
    assert_eq!(held(&lab), Some(first));
    lab.session.projection.choose_instrument(second)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!((held(&lab), lab.playing()?), (Some(first), Some(second)));
    lab.up()?;
    lab.press()?;
    assert_eq!(held(&lab), Some(second));
    lab.up()
}

#[test]
fn the_selector_works_in_arrangement_and_follows_a_rename() -> TestResult {
    use crate::app::{
        preview::Workspace,
        workspace::{Editor, Visit},
    };
    let (mut lab, [_, second, _]) = song()?;
    let editor = Editor::Preview(Workspace::Arrangement);
    lab.session.nav.show(&mut lab.ui, editor, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.next_instrument()?;
    lab.click("add-track")?;
    let snapshot = lab.session.owner.borrow().core.snapshot();
    let Some(Track::Instrument(added)) = snapshot.document().data().tracks.last() else {
        return Err("added track".into());
    };
    assert_eq!(added.instrument, Some(second));

    let mut names = lab.session.instruments.names().get()?;
    names.insert(second, "Renamed".to_owned());
    lab.session.instruments.follow(names)?;
    Driver::new(&mut lab.ui).settle()?;
    let selector = lab
        .ui
        .find_descendant(&lab.root, "active-instrument")?
        .ok_or("selector")?;
    let select = lab
        .ui
        .find_descendant(&selector, "select")?
        .ok_or("anchor")?;
    let value = Driver::new(&mut lab.ui).semantics(&select)?.value;
    assert!(format!("{value:?}").contains("Renamed"), "{value:?}");
    assert_eq!(lab.playing()?, Some(second));
    Ok(())
}
