//! Closes a document after its last save decision.
use super::*;

pub(crate) struct CloseDocument {
    pub(super) workspace: Workspace,
    pub(crate) id: NativeDocumentId,
    pub(super) expected: perty_project::authoring::revision::ProjectRevision,
    pub(super) history: HistoryStateId,
    pub(super) disposition: CloseDisposition,
}

impl CloseDocument {
    pub fn finish(self) -> Result<Option<String>, Error> {
        let mut service = self.workspace.files.borrow_mut();
        let now = service.observe(&self.id)?;
        if now.observed_revision != self.expected || now.observed_state != self.history {
            return Err("The document changed before replacement".into());
        }
        let receipt = service.close(&self.id, self.disposition)?;
        if receipt.cleanup.is_empty()
            && receipt.warning.is_none()
            && receipt.abandoned_allocation.is_none()
        {
            Ok(None)
        } else {
            Ok(Some(format!(
                "Recovery cleanup: {:?}; warning: {:?}; abandoned allocation: {:?}",
                receipt.cleanup, receipt.warning, receipt.abandoned_allocation
            )))
        }
    }
}
