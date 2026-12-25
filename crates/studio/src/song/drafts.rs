//! Note Script text not yet applied to the document.
use pert_ui::{RuntimeError, Signal, StateOwner};
use perty_project::identity::NodeId;
use std::{cell::RefCell, collections::BTreeMap};

/// A card and its Inspector share one buffer even across canvas remounts.
#[derive(Default)]
pub(crate) struct NoteDrafts(RefCell<BTreeMap<NodeId, NoteDraft>>);

/// The text being edited, the source its edit began from and the saved source.
#[derive(Clone)]
pub(crate) struct NoteDraft {
    pub(crate) text: Signal<String>,
    pub(crate) base: Signal<String>,
    pub(crate) saved: Signal<String>,
}

impl NoteDrafts {
    /// The shared draft of a node's Note Script, whose saved source is `source`.
    pub(crate) fn open(
        &self,
        ui: &impl StateOwner,
        node: NodeId,
        source: &str,
    ) -> Result<NoteDraft, RuntimeError> {
        let mut drafts = self.0.borrow_mut();
        let new = || NoteDraft {
            text: ui.signal(source.to_owned()),
            base: ui.signal(source.to_owned()),
            saved: ui.signal(source.to_owned()),
        };
        let entry = drafts.entry(node).or_insert_with(new);
        let saved = entry.saved.get()?;
        if saved != source {
            let text = entry.text.get()?;
            if text == saved || text == source {
                *entry = new();
            } else {
                // Preserve both the draft and its original conflict check.
                entry.saved = ui.signal(source.to_owned());
            }
        }
        Ok(entry.clone())
    }
}
