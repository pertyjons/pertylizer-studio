//! What sections and tempo changes share: they are edited in the timeline and in Inspector.
use super::*;
use crate::{app::roll::inspector::Inspector, document::Error};
use pert_ui::WidgetId;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
pub(super) struct Marks {
    pub owner: SongOwner,
    /// Knows which mark is chosen.
    pub inspector: Inspector,
    pub message: crate::console::EditorStatus,
    /// Where a field of Inspector is looked up.
    pub root: Rc<RefCell<Option<WidgetId>>>,
}

impl Marks {
    /// Whether the edit was accepted. The reason is shown when it was not.
    pub fn apply(
        &self,
        edit: impl FnOnce(&ProjectSnapshot) -> Result<Op, Error>,
    ) -> Result<bool, RuntimeError> {
        let snapshot = self.owner.borrow().core.snapshot();
        let result = edit(&snapshot).and_then(|op| self.owner.borrow_mut().apply(op));
        let accepted = result.is_ok();
        self.message.set(Message::outcome(result))?;
        Ok(accepted)
    }

    /// Opens Inspector at a field of the chosen mark.
    pub fn edit_field(
        &self,
        cx: &EventContext,
        page: String,
        field: &'static str,
    ) -> Result<(), RuntimeError> {
        crate::components::panels::show(&self.inspector.controller, "inspector")?;
        let (root, message) = (self.root.borrow().clone(), self.message.clone());
        // A menu takes the keyboard back when it closes, so this waits until then.
        cx.defer(move |ui| {
            // Inspector builds its page first.
            ui.flush(ui.now())?;
            let page = root.map_or(Ok(None), |root| ui.find_descendant(&root, &page))?;
            let field = page.map_or(Ok(None), |page| ui.find_descendant(&page, field))?;
            match field {
                Some(field) => ui.reveal_and_focus(&field).map(|_| ()),
                None => message.set("Unpin Inspector to change this".into()),
            }
        })?;
        Ok(())
    }
}
