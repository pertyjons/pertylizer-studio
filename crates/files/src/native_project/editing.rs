//! Atomic edits and history on an open document.
use super::*;

impl NativeProjectFiles {
    /// Publish an atomic authored edit.
    pub fn edit(
        &mut self,
        id: &NativeDocumentId,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<OperationResult, NativeServiceError> {
        let application = self.application_mut(id)?;
        let prepared = application.prepare(expected, edit)?;
        Self::publish_edit(application.reserve(prepared), false)
    }

    /// Refuse a partial proposal before publication when the frontend promises an atomic gesture.
    pub fn edit_complete(
        &mut self,
        id: &NativeDocumentId,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<OperationResult, NativeServiceError> {
        let application = self.application_mut(id)?;
        let prepared = application.prepare(expected, edit)?;
        Self::publish_edit(application.reserve(prepared), true)
    }

    pub fn trim_history(
        &mut self,
        id: &NativeDocumentId,
        count: perty_project::authoring::operations::HistoryUnitCount,
    ) -> Result<perty_project::authoring::operations::HistoryTrimReport, NativeServiceError> {
        Ok(self
            .application_mut(id)?
            .trim_history(count)
            .map_err(SaveError::from)?)
    }

    pub fn change_history(
        &mut self,
        id: &NativeDocumentId,
        expected: ExpectedRevision,
        direction: perty_project::authoring::operations::HistoryDirection,
    ) -> Result<OperationResult, NativeServiceError> {
        let application = self.application_mut(id)?;
        let prepared = application.prepare_history(expected, direction)?;
        Self::publish_edit(application.reserve(prepared), false)
    }

    pub(super) fn application_mut(
        &mut self,
        id: &NativeDocumentId,
    ) -> Result<&mut ApplicationCore, NativeServiceError> {
        let index = self.index(id)?;
        Ok(&mut self.documents[index]
            .as_mut()
            .ok_or(NativeServiceError::ClosedDocument)?
            .application)
    }

    fn publish_edit(
        reservation: OperationReservation<'_>,
        require_complete: bool,
    ) -> Result<OperationResult, NativeServiceError> {
        Ok(match reservation {
            OperationReservation::Ready(reserved) => {
                let proposal = reserved.proposed_result();
                if require_complete
                    && (!proposal.diagnostics().is_empty()
                        || proposal.effect()
                            == perty_project::authoring::operations::OperationEffect::Partial)
                {
                    return Err(NativeServiceError::IncompleteEdit(
                        proposal.diagnostics().to_vec(),
                    ));
                }
                reserved.publish()
            }
            OperationReservation::Refused(result) => result,
            OperationReservation::Foreign(_) => return Err(NativeServiceError::ClosedDocument),
        })
    }
}
