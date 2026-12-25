//! Recovery discovery, inspection, reconnection and cleanup.
use super::*;

impl NativeProjectFiles {
    pub fn recovery_policy(&self) -> RecoveryPolicy {
        self.root.files().recovery_policy()
    }
    pub fn preview_recovery(
        &mut self,
        id: &RecoveryId,
    ) -> Result<LoadedProject, NativeServiceError> {
        Ok(self.root.preview_recovery(id)?)
    }
    pub fn session_recovery(
        &self,
        id: &NativeDocumentId,
    ) -> Result<Option<RecoveryId>, NativeServiceError> {
        Ok(self.root.files().session_recovery(&id.0)?)
    }
    pub fn pending_cleanup(&self) -> impl Iterator<Item = RecoveryId> + '_ {
        self.root.files().pending_cleanup()
    }
    pub fn discover_recovery(&mut self) -> Result<RecoveryDiscovery, NativeServiceError> {
        Ok(self.root.offer_recovery()?)
    }

    pub fn open_recovery(
        &mut self,
        offer: &RecoveryId,
        mode: RecoveryOpenMode,
    ) -> Result<(NativeDocumentId, Option<RecoveryCleanup<NativeFileError>>), NativeServiceError>
    {
        let index = self.vacant()?;
        let opened = match mode {
            RecoveryOpenMode::Reconnect => {
                self.root.open_recovered(offer, self.application_limits)?
            }
            RecoveryOpenMode::Unsaved => self
                .root
                .open_recovery_unsaved(offer, self.application_limits)?,
        };
        let id = NativeDocumentId(opened.session);
        self.documents[index] = Some(ColdDocument {
            id: id.clone(),
            application: opened.application.into(),
        });
        Ok((id, opened.cleanup))
    }

    pub fn discard_recovery(
        &mut self,
        offer: &RecoveryId,
    ) -> Result<RecoveryCleanup<NativeFileError>, NativeServiceError> {
        Ok(self.root.discard_offer(offer)?)
    }

    pub fn retry_recovery_cleanup(
        &mut self,
        recovery: &RecoveryId,
    ) -> Result<RecoveryCleanup<NativeFileError>, NativeServiceError> {
        Ok(self.root.retry_cleanup(recovery)?)
    }

    pub fn abandon_recovery(
        &mut self,
        recovery: &RecoveryId,
    ) -> Result<RecoveryAbandonment, NativeServiceError> {
        Ok(self.root.abandon_recovery(recovery)?)
    }

    pub fn retry_recovery_allocation(
        &mut self,
        document: &NativeDocumentId,
    ) -> Result<(), NativeServiceError> {
        Ok(self.root.retry_recovery_allocation(&document.0)?)
    }

    pub fn abandon_recovery_allocation(
        &mut self,
        document: &NativeDocumentId,
    ) -> Result<RecoveryAllocationAbandonment, NativeServiceError> {
        Ok(self.root.abandon_recovery_allocation(&document.0)?)
    }
}
