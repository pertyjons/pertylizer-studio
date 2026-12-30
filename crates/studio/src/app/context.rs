//! The document's active instrument. Editors choose one, and the transport can
//! pin another for playing. Focus alone never changes either.
mod selector;
use pert_ui::prelude::*;
use perty_project::identity::InstrumentId;
pub(super) use selector::group;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(super) type Names = BTreeMap<InstrumentId, String>;

#[derive(Clone)]
pub(super) struct Instruments {
    ids: Rc<RefCell<BTreeSet<InstrumentId>>>,
    names: Signal<Names>,
    /// The latest choice in an editor, which Patch Editor shows.
    chosen: Signal<Option<InstrumentId>>,
    /// What the keys play. It equals `chosen` unless it is pinned.
    playing: Signal<Option<InstrumentId>>,
    pinned: Signal<bool>,
    /// The instruments chosen in this session, latest first.
    recent: Signal<Vec<InstrumentId>>,
}

impl Instruments {
    pub(super) fn new(ui: &Runtime, names: Names, initial: Option<InstrumentId>) -> Self {
        let initial = initial.filter(|id| names.contains_key(id));
        Self {
            chosen: ui.signal(initial),
            playing: ui.signal(initial),
            pinned: ui.signal(false),
            recent: ui.signal(initial.into_iter().collect()),
            ids: Rc::new(RefCell::new(names.keys().copied().collect())),
            names: ui.signal(names),
        }
    }

    pub(super) fn key(id: InstrumentId) -> String {
        format!("instrument-{}", id.as_u64())
    }

    pub(super) fn resolve(&self, key: Option<&str>) -> Option<InstrumentId> {
        let id = key?.strip_prefix("instrument-")?.parse().ok()?;
        self.ids.borrow().contains(&id).then_some(id)
    }

    /// The project's instrument names, which follow every edit and history.
    pub(super) fn names(&self) -> ReadSignal<Names> {
        self.names.read_only()
    }

    /// Takes the project's instruments. A removed one gives way to the instrument that
    /// was chosen before it, or else the first, and loses its pin.
    pub(super) fn follow(&self, names: Names) -> Result<(), RuntimeError> {
        if self.names.get()? == names {
            return Ok(());
        }
        self.ids.replace(names.keys().copied().collect());
        let mut recent = self.recent.get()?;
        recent.retain(|id| names.contains_key(id));
        let missing = |id: Option<InstrumentId>| id.is_none_or(|id| !names.contains_key(&id));
        if missing(self.chosen.get()?) {
            let next = recent.first().or_else(|| names.keys().next()).copied();
            self.chosen.set(next)?;
        }
        if missing(self.playing.get()?) {
            self.pinned.set(false)?;
        }
        if !self.pinned.get()? {
            self.playing.set(self.chosen.get()?)?;
        }
        self.recent.set(recent)?;
        self.names.set(names)
    }

    /// Takes a choice made in an editor. A pin keeps what the keys play.
    pub(super) fn choose(&self, key: Option<&str>) -> Result<(), RuntimeError> {
        if let Some(id) = self.resolve(key) {
            self.chosen.set(Some(id))?;
            self.recent.update(|recent| {
                recent.retain(|other| *other != id);
                recent.insert(0, id);
            })?;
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

    /// Every instrument, the latest chosen first and the rest in project order.
    pub(super) fn by_recency(&self) -> Result<Vec<InstrumentId>, RuntimeError> {
        let mut ids = self.recent.get()?;
        let rest: Vec<_> = (self.ids.borrow().iter().copied())
            .filter(|id| !ids.contains(id))
            .collect();
        ids.extend(rest);
        Ok(ids)
    }

    /// The instrument that the keys, a pattern loop and Add track use.
    pub(super) fn target(&self) -> ReadSignal<Option<InstrumentId>> {
        self.playing.read_only()
    }
}

#[cfg(test)]
mod tests;
