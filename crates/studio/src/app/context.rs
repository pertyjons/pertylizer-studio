//! Document-local audition follows explicit instrument choices, independent of editor focus.
use pert_ui::prelude::*;
use perty_project::identity::InstrumentId;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(super) type Names = BTreeMap<InstrumentId, String>;

#[derive(Clone)]
pub(super) struct Instruments {
    ids: Rc<BTreeSet<InstrumentId>>,
    names: Signal<Names>,
    following: Signal<Option<InstrumentId>>,
    pinned: Signal<Option<InstrumentId>>,
}

impl Instruments {
    pub(super) fn new(ui: &Runtime, names: Names, initial: Option<InstrumentId>) -> Self {
        Self {
            following: ui.signal(initial.filter(|id| names.contains_key(id))),
            pinned: ui.signal(None),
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

    pub(super) fn choose(&self, key: Option<&str>) -> Result<(), RuntimeError> {
        if let Some(id) = self.resolve(key) {
            self.following.set(Some(id))?;
        }
        Ok(())
    }

    pub(super) fn toggle_pin(&self) -> Result<(), RuntimeError> {
        let next = if self.pinned.get()?.is_some() {
            None
        } else {
            self.following.get()?
        };
        self.pinned.set(next)
    }

    pub(super) fn pin(&self) -> ReadSignal<Option<InstrumentId>> {
        self.pinned.read_only()
    }

    pub(super) fn target(&self) -> Result<ReadSignal<Option<InstrumentId>>, RuntimeError> {
        ReadSignal::combine((&self.following, &self.pinned), |(choice, pin)| {
            pin.or(*choice)
        })
    }
}

#[cfg(test)]
mod tests;
