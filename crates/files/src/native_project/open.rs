//! Create, open, and stage documents.
use super::*;

/// Non-undoable first-document intent. A workspace already holding an
/// incumbent must use a replacement transaction with its revision and history.
pub enum InitialProjectIntent {
    New,
    Detached(Box<LoadedProject>),
    Native(SavePath),
}

impl NativeProjectFiles {
    pub fn stage_cold_open(
        &mut self,
        incumbent: &NativeDocumentId,
        intent: ColdOpenIntent,
    ) -> Result<(NativeDocumentId, Option<RecoveryCleanup<NativeFileError>>), NativeServiceError>
    {
        let index = self.vacant()?;
        let previous = self.index(incumbent)?;
        let owner = self.documents[previous]
            .as_ref()
            .ok_or(NativeServiceError::ClosedDocument)?;
        owner.application.check_close()?;
        let opened = self.root.stage_cold_open(
            &incumbent.0,
            &owner.application,
            intent,
            self.application_limits,
        )?;
        let id = NativeDocumentId(opened.session);
        self.documents[index] = Some(ColdDocument {
            id: id.clone(),
            application: opened.application.into(),
        });
        Ok((id, opened.cleanup))
    }

    pub fn open_initial(
        &mut self,
        intent: InitialProjectIntent,
    ) -> Result<NativeDocumentId, NativeServiceError> {
        if self.documents.iter().any(Option::is_some) {
            return Err(NativeServiceError::IncumbentPresent);
        }
        match intent {
            InitialProjectIntent::New => self.create(),
            InitialProjectIntent::Detached(project) => self.open_detached(*project),
            InitialProjectIntent::Native(path) => self.open(path),
        }
    }

    /// Create a distinct untitled lifetime without changing any open document.
    pub fn create(&mut self) -> Result<NativeDocumentId, NativeServiceError> {
        let index = self.vacant()?;
        let (session, application) = self.root.create_initial(self.application_limits)?;
        let id = NativeDocumentId(session);
        self.documents[index] = Some(ColdDocument {
            id: id.clone(),
            application: application.into(),
        });
        Ok(id)
    }

    /// Admit a bundled example as a separate untitled editing lifetime.
    pub fn open_detached(
        &mut self,
        loaded: LoadedProject,
    ) -> Result<NativeDocumentId, NativeServiceError> {
        let index = self.vacant()?;
        let (session, application) = self.root.open_detached(loaded, self.application_limits)?;
        let id = NativeDocumentId(session);
        self.documents[index] = Some(ColdDocument {
            id: id.clone(),
            application: application.into(),
        });
        Ok(id)
    }

    /// Open validated native content under private file authority.
    pub fn open(&mut self, path: SavePath) -> Result<NativeDocumentId, NativeServiceError> {
        let index = self.vacant()?;
        let (session, application) = self.root.open_native(path, self.application_limits)?;
        let id = NativeDocumentId(session);
        self.documents[index] = Some(ColdDocument {
            id: id.clone(),
            application: application.into(),
        });
        Ok(id)
    }
}
