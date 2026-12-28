//! Confirms edits that the renderer has applied.
use super::*;

impl State {
    pub(super) fn applied(&self, press: &Press) -> Result<(), RuntimeError> {
        // Take the single-slot UI receipt before reading the committed watermark so a
        // concurrent commit confirmed before take_receipt() is always observed here, and any
        // commit confirmed after take_receipt() triggers a fresh Event::Applied wake-up.
        let receipt = press
            .controls
            .take_receipt()
            .map_err(pert_ui::ApplicationError::new)?;
        let committed_id = press.controls.last_committed();
        let mut newest_confirmed = None;
        {
            let mut pending = self.pending_committed.borrow_mut();
            while pending.front().is_some_and(|(id, _)| *id <= committed_id) {
                if let Some((_, snap)) = pending.pop_front() {
                    newest_confirmed = Some(snap);
                }
            }
        }
        if let Some(confirmed) = newest_confirmed {
            self.running_snapshot.replace(Some(confirmed));
        }
        if let Some(publication) = receipt
            && self
                .waiting
                .get()
                .is_some_and(|(id, _)| id == publication.id)
        {
            self.waiting.set(None);
            // The status belongs to the newer edit until its plan plays.
            if self.updating.get() {
                // The plan on its way holds every committed edit, but not a gesture.
                if publication.edit.phase != live_edit::Phase::Committed {
                    self.deferred.replace(Some(publication));
                }
            } else {
                self.live
                    .set(live_edit::format_applied(&publication.edit))?;
            }
        }
        let dismissed_id = press.controls.last_dismissed();
        if self
            .waiting
            .get()
            .is_some_and(|(id, phase)| phase != live_edit::Phase::Committed && id <= dismissed_id)
        {
            self.waiting.set(None);
        }
        Ok(())
    }
}
