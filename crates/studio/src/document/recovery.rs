//! Explicit recovery commands retain the selected offer until it is answered.
use super::*;

/// A recovery file that waits for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Offer {
    pub(crate) id: RecoveryId,
    /// The name of the project in it, if it can be read.
    pub(crate) name: Option<String>,
    /// It opens as the project it was made from, or as a copy when that has changed since.
    pub(crate) mode: RecoveryOpenMode,
}

pub(super) struct Selected {
    offer: Offer,
    /// What the status line says about it.
    description: Result<String, String>,
}

impl Workspace {
    pub fn has_recovery(&self) -> bool {
        self.files.borrow().recovery_policy() == RecoveryPolicy::Enabled
    }

    /// The selected recovery file.
    pub(crate) fn offer(&self) -> Option<Offer> {
        self.offer.borrow().as_ref().map(|s| s.offer.clone())
    }

    pub(super) fn selected(&self) -> Result<RecoveryId, Error> {
        (self.offer.borrow().as_ref())
            .map(|selected| selected.offer.id.clone())
            .ok_or_else(|| "Select a recovery file first".into())
    }

    /// Selects the next recovery file, unless one is selected already, and describes it.
    pub fn find_recovery(&self) -> Result<String, Error> {
        if self.offer.borrow().is_none() {
            let discovery = self.files.borrow_mut().discover_recovery()?;
            let (id, mode) = match discovery {
                RecoveryDiscovery::Exhausted => return Ok("No more recovery files found".into()),
                RecoveryDiscovery::Offer(id) => (id, RecoveryOpenMode::Reconnect),
                RecoveryDiscovery::Inspection(id) => (id, RecoveryOpenMode::Unsaved),
            };
            let preview = self.files.borrow_mut().preview_recovery(&id);
            let (name, description) = match preview {
                Ok(preview) => {
                    let data = preview.document().data();
                    let name = match data.metadata.name.as_str() {
                        "" => "Untitled project",
                        name => name,
                    };
                    (
                        Some(name.to_owned()),
                        Ok(format!("Selected recovery: {name}")),
                    )
                }
                Err(error) => (None, Err(error.to_string())),
            };
            let offer = Offer { id, name, mode };
            self.offer.replace(Some(Selected { offer, description }));
        }
        let selected = self.offer.borrow();
        let selected = selected.as_ref().ok_or("Select a recovery file first")?;
        selected.description.clone().map_err(Error::from)
    }

    pub fn recover(
        &self,
        incumbent: &NativeDocumentId,
        mode: RecoveryOpenMode,
    ) -> Result<(Document, Option<String>), Error> {
        self.check_take()?;
        let id = self.selected()?;
        let (document, cleanup) = self
            .files
            .borrow_mut()
            .stage_cold_open(incumbent, ColdOpenIntent::Recovery(id, mode))
            .inspect_err(|_| {
                // Its file can have been saved since it was found. A copy needs no file.
                if let Some(selected) = &mut *self.offer.borrow_mut() {
                    selected.offer.mode = RecoveryOpenMode::Unsaved;
                }
            })?;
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
            other => Err(format!(
                "The recovery file could not be removed. Keep it for later to go on. {other:?}"
            )
            .into()),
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
        let mut files = self.files.borrow_mut();
        let id = files.pending_cleanup().next();
        let Some(id) = id else {
            return Ok("No pending recovery cleanup".into());
        };
        let result = files.retry_recovery_cleanup(&id)?;
        if matches!(result, RecoveryCleanup::Removed(_))
            && self.selected().is_ok_and(|selected| selected == id)
        {
            self.offer.take();
        }
        Ok(format!("Recovery cleanup: {result:?}"))
    }
}
impl Document {
    pub fn recovery_checkpoint(&self) -> Result<String, Error> {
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
        self.workspace
            .files
            .borrow_mut()
            .retry_recovery_allocation(&self.id)?;
        self.recovery_checkpoint()
    }
}
