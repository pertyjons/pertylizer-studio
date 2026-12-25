//! Explicit recovery commands retain the selected offer until it is answered.
use super::*;

impl Workspace {
    pub fn has_selected_offer(&self) -> bool {
        self.offer.borrow().is_some()
    }

    pub fn has_recovery(&self) -> bool {
        self.files.borrow().recovery_policy() == RecoveryPolicy::Enabled
    }

    fn selected(&self) -> Result<RecoveryId, Error> {
        self.offer
            .borrow()
            .clone()
            .ok_or_else(|| "Select a recovery file first".into())
    }

    pub fn find_recovery(&self) -> Result<String, Error> {
        crate::isolation::files()?;
        if self.offer.borrow().is_none() {
            let discovery = self.files.borrow_mut().discover_recovery()?;
            match discovery {
                RecoveryDiscovery::Exhausted => return Ok("No more recovery files found".into()),
                RecoveryDiscovery::Offer(id) | RecoveryDiscovery::Inspection(id) => {
                    self.offer.replace(Some(id));
                }
            }
        }
        let id = self.selected()?;
        let preview = self.files.borrow_mut().preview_recovery(&id)?;
        let data = preview.document().data();
        let name = if data.metadata.name.is_empty() {
            "Untitled project"
        } else {
            &data.metadata.name
        };
        Ok(format!(
            "Selected recovery: {name} · {}",
            data.allocation.namespace()
        ))
    }

    pub fn recover(
        &self,
        incumbent: &NativeDocumentId,
        mode: RecoveryOpenMode,
    ) -> Result<(Document, Option<String>), Error> {
        crate::isolation::files()?;
        let id = self.selected()?;
        let (document, cleanup) = self
            .files
            .borrow_mut()
            .stage_cold_open(incumbent, ColdOpenIntent::Recovery(id, mode))?;
        self.offer.take();
        Ok((
            self.with_candidate(&document, true, || self.document(document.clone()))?,
            cleanup.map(|result| format!("Recovery cleanup: {result:?}")),
        ))
    }

    pub fn discard_offer(&self) -> Result<String, Error> {
        let result = self
            .files
            .borrow_mut()
            .discard_recovery(&self.selected()?)?;
        match result {
            RecoveryCleanup::Removed(_) => {
                self.offer.take();
                Ok("Discarded selected recovery".into())
            }
            other => Ok(format!("Recovery discard incomplete: {other:?}")),
        }
    }

    pub fn leave_offer(&self) -> Result<String, Error> {
        let _released = self
            .files
            .borrow_mut()
            .abandon_recovery(&self.selected()?)?;
        self.offer.take();
        Ok("Released selected recovery. Its files remain on disk.".into())
    }

    pub fn retry_cleanup(&self) -> Result<String, Error> {
        crate::isolation::files()?;
        let mut files = self.files.borrow_mut();
        let id = files.pending_cleanup().next();
        let Some(id) = id else {
            return Ok("No pending recovery cleanup".into());
        };
        let result = files.retry_recovery_cleanup(&id)?;
        if matches!(result, RecoveryCleanup::Removed(_))
            && self.offer.borrow().as_ref() == Some(&id)
        {
            self.offer.take();
        }
        Ok(format!("Recovery cleanup: {result:?}"))
    }
}
impl Document {
    pub fn recovery_checkpoint(&self) -> Result<String, Error> {
        crate::isolation::files()?;
        let receipt = match self.save(self.snapshot.revision().expected(), SaveIntent::Autosave) {
            Ok(receipt) => receipt,
            Err(error) => {
                if let perty_files::native_project::NativeServiceError::Publication(failure) =
                    error.as_ref()
                    && let SaveError::RecoveryCleanupPending { source, .. } = &failure.cause
                {
                    return Ok(format!("Recovery copy saved. Cleanup pending: {source}"));
                }
                return Err(error);
            }
        };
        Ok(if receipt.cleanup.is_empty() {
            "Recovery copy saved".into()
        } else {
            format!("Recovery copy saved. Cleanup: {:?}", receipt.cleanup)
        })
    }

    pub fn retry_recovery_allocation(&self) -> Result<String, Error> {
        crate::isolation::files()?;
        self.workspace
            .files
            .borrow_mut()
            .retry_recovery_allocation(&self.id)?;
        self.recovery_checkpoint()
    }
}
