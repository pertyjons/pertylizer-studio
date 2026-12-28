//! The document's active instrument. Editors choose one, and the transport can
//! pin another for playing. Focus alone never changes either.
mod selector;
use pert_ui::prelude::*;
use perty_project::identity::InstrumentId;
pub(super) use selector::group;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(super) type Names = BTreeMap<InstrumentId, String>;

#[derive(Clone)]
pub(super) struct Instruments {
    ids: Rc<BTreeSet<InstrumentId>>,
    names: Signal<Names>,
    /// The latest choice in an editor, which Patch Editor shows.
    chosen: Signal<Option<InstrumentId>>,
    /// What the keys play. It equals `chosen` unless it is pinned.
    playing: Signal<Option<InstrumentId>>,
    pinned: Signal<bool>,
}

impl Instruments {
    pub(super) fn new(ui: &Runtime, names: Names, initial: Option<InstrumentId>) -> Self {
        let initial = initial.filter(|id| names.contains_key(id));
        Self {
            chosen: ui.signal(initial),
            playing: ui.signal(initial),
            pinned: ui.signal(false),
            ids: Rc::new(names.keys().copied().collect()),
            names: ui.signal(names),
        }
    }

    pub(super) fn key(id: InstrumentId) -> String {
        format!("instrument-{}", id.as_u64())
    }

    pub(super) fn resolve(&self, key: Option<&str>) -> Option<InstrumentId> {
        let id = key?.strip_prefix("instrument-")?.parse().ok()?;
        self.ids.contains(&id).then_some(id)
    }

    /// The project's instrument names, which follow renaming and history.
    pub(super) fn names(&self) -> ReadSignal<Names> {
        self.names.read_only()
    }

    pub(super) fn rename(&self, names: Names) -> Result<(), RuntimeError> {
        if self.names.get()? != names {
            self.names.set(names)?;
        }
        Ok(())
    }

    /// Takes a choice made in an editor. A pin keeps what the keys play.
    pub(super) fn choose(&self, key: Option<&str>) -> Result<(), RuntimeError> {
        if let Some(id) = self.resolve(key) {
            self.chosen.set(Some(id))?;
            if !self.pinned.get()? {
                self.playing.set(Some(id))?;
            }
        }
        Ok(())
    }

    /// Pins what the keys play, or returns them to the latest choice.
    /// Without an instrument there is nothing to pin.
    pub(super) fn set_pinned(&self, on: bool) -> Result<(), RuntimeError> {
        let on = on && self.playing.get()?.is_some();
        self.pinned.set(on)?;
        if !on {
            self.playing.set(self.chosen.get()?)?;
        }
        Ok(())
    }

    pub(super) fn pinned(&self) -> ReadSignal<bool> {
        self.pinned.read_only()
    }

    /// The instrument that Patch Editor shows and the browsers mark.
    pub(super) fn chosen(&self) -> ReadSignal<Option<InstrumentId>> {
        self.chosen.read_only()
    }

    /// The instrument that the keys, a pattern loop and Add track use.
    pub(super) fn target(&self) -> ReadSignal<Option<InstrumentId>> {
        self.playing.read_only()
    }
}

#[cfg(test)]
mod tests;
