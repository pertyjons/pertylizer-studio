//! Note Script text not yet applied to the document.
use crate::{
    scripting::script::{bound, graph_of},
    views::module::script_editor::Bindings,
};
use pert_ui::{ReadSignal, RuntimeError, Signal, StateOwner};
use perty_project::{
    authoring::revision::ProjectSnapshot,
    identity::{InstrumentId, NodeId},
};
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

/// The Script open in Patch Editor's Script editor.
pub(crate) struct ScriptDraft {
    pub(crate) instrument: InstrumentId,
    pub(crate) node: NodeId,
    pub(crate) text: ReadSignal<String>,
    pub(crate) bindings: ReadSignal<Bindings>,
}

/// Script text that would be lost with the document, because no edit holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unapplied {
    node: NodeId,
    text: String,
    bindings: Bindings,
}

impl crate::song::Song {
    pub(crate) fn unapplied_scripts(&self) -> Result<Vec<Unapplied>, RuntimeError> {
        let mut unapplied = Vec::new();
        for (node, draft) in &*self.note_drafts.0.borrow() {
            let text = draft.text.get()?;
            if text != draft.saved.get()? {
                unapplied.push(Unapplied {
                    node: *node,
                    text,
                    bindings: Bindings::new(),
                });
            }
        }
        if let Some(draft) = &*self.script_draft.borrow() {
            let shown = (draft.text.get()?, draft.bindings.get()?);
            // Undo changes or removes the project's Script but leaves the editor's text.
            if script(&self.core.snapshot(), draft).as_ref() != Some(&shown) {
                let (text, bindings) = shown;
                unapplied.push(Unapplied {
                    node: draft.node,
                    text,
                    bindings,
                });
            }
        }
        Ok(unapplied)
    }

    /// Whether the Script editor holds text for this Script that the project lacks.
    pub(crate) fn script_unapplied(&self, node: NodeId) -> Result<bool, RuntimeError> {
        let draft = self.script_draft.borrow();
        let instrument = draft.as_ref().filter(|draft| draft.node == node);
        instrument.map_or(Ok(false), |draft| {
            self.script_differs(draft.instrument, &self.core.snapshot())
        })
    }

    /// Whether the Script editor holds text for the instrument that `snapshot` lacks.
    pub(crate) fn script_differs(
        &self,
        instrument: InstrumentId,
        snapshot: &ProjectSnapshot,
    ) -> Result<bool, RuntimeError> {
        let draft = self.script_draft.borrow();
        let Some(draft) = draft.as_ref().filter(|d| d.instrument == instrument) else {
            return Ok(false);
        };
        let shown = (draft.text.get()?, draft.bindings.get()?);
        Ok(script(snapshot, draft) != Some(shown))
    }
}

/// The project's version of the Script, unless it has been removed.
fn script(snapshot: &ProjectSnapshot, draft: &ScriptDraft) -> Option<(String, Bindings)> {
    let instruments = &snapshot.document().data().instruments;
    let instance = instruments.iter().find(|i| i.id == draft.instrument)?;
    let script = graph_of(instance, draft.node)?.script(draft.node)?;
    Some((script.source().as_str().to_owned(), bound(script)))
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
