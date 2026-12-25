//! Application file service for separately owned, editing-only native documents.
//!
//! This service owns cold native sessions and optional filesystem recovery.
//! It cannot replace a running GUI project. Its callers serialize filesystem
//! namespace changes during I/O, as required by the durable file adapter.
mod editing;
mod error;
mod open;
mod packages;
mod recording;
mod recovery;
mod saving;
use crate::io::native_project::NativeFileBackend;
pub use crate::io::native_project::{NativeFileError, open_regular};
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use crate::io::native_recovery::{Detachment, RecoveryError};
pub use crate::io::native_recovery_root::{NativeRecoveryRoot, RecoveryRootError};
pub use error::NativeServiceError;
pub use open::InitialProjectIntent;
pub use packages::{PackageFileError, PackageSelection};
use perty_project::{
    archive::ArchiveLimits,
    authoring::{
        application::{ApplicationReservation, ApplicationService},
        operations::{ApplicationLimits, AtomicEdit, OperationAdmissionError, OperationResult},
        revision::{ExpectedRevision, ProjectSnapshot},
        save::*,
    },
};
use recording::Mounted;
pub use recording::{LoopPublication, RetainedLoop};
pub use saving::native_destination;
use std::{collections::TryReserveError, convert::Infallible, sync::Arc};

#[derive(Debug, Clone, Copy)]
pub struct NativeFileLimits {
    pub archive: ArchiveLimits,
    pub application: ApplicationLimits,
    pub saves: SaveLimits,
    pub opens: FileOpenLimits,
}

/// Opaque root-minted identity. Closing expires every copy of this handle.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct NativeDocumentId(SaveSessionId);

struct ColdDocument {
    id: NativeDocumentId,
    application: Mounted,
}

/// Keep one instance for the application lifetime. All file authority and
/// document mutation stay here. Callers may inspect the application by shared reference.
pub struct NativeProjectFiles {
    job_output: std::sync::Weak<SavePath>,
    require_new_exports: bool,
    root: ProjectFileRoot<NativeFileBackend>,
    reserved_root: NativeRecoveryRoot,
    archive_limits: ArchiveLimits,
    capture_storage: perty_project::snapshot_storage::SnapshotStorageBytes,
    documents: Vec<Option<ColdDocument>>,
    application_limits: ApplicationLimits,
}
impl NativeProjectFiles {
    pub fn new(
        limits: NativeFileLimits,
        recovery_root: NativeRecoveryRoot,
    ) -> Result<Self, NativeServiceError> {
        Self::from_backend(
            limits,
            NativeFileBackend::new(limits.archive, recovery_root),
        )
    }
    /// New destinations must be absent. Replacing an active document requires
    /// its last observed publication at that exact name.
    pub fn guarded(
        limits: NativeFileLimits,
        recovery_root: NativeRecoveryRoot,
    ) -> Result<Self, NativeServiceError> {
        let mut backend = NativeFileBackend::new(limits.archive, recovery_root);
        backend.require_witness = true;
        Self::from_backend(limits, backend)
    }
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub fn guarded_with_recovery(
        limits: NativeFileLimits,
        recovery_root: NativeRecoveryRoot,
    ) -> Result<Self, NativeServiceError> {
        let mut backend = NativeFileBackend::new(limits.archive, recovery_root);
        backend.require_witness = true;
        backend.enable_recovery();
        Self::from_backend(limits, backend)
    }
    /// Opt in to Linux filesystem recovery under a private configured root.
    /// Store access is lazy so cache failure cannot block a manual publication.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub fn with_recovery(
        limits: NativeFileLimits,
        recovery_root: NativeRecoveryRoot,
    ) -> Result<Self, NativeServiceError> {
        let mut backend = NativeFileBackend::new(limits.archive, recovery_root);
        backend.enable_recovery();
        Self::from_backend(limits, backend)
    }

    fn from_backend(
        limits: NativeFileLimits,
        backend: NativeFileBackend,
    ) -> Result<Self, NativeServiceError> {
        let mut documents = Vec::new();
        documents.try_reserve_exact(limits.saves.sessions.get())?;
        documents.resize_with(limits.saves.sessions.get(), || None);
        let require_new_exports = backend.require_witness;
        let reserved_root = backend.reserved_root().clone();
        let root = ProjectFileRoot::new(backend, limits.saves, limits.opens)
            .map_err(|error| NativeServiceError::Save(error.cause))?;
        Ok(Self {
            job_output: Default::default(),
            require_new_exports,
            root,
            reserved_root,
            archive_limits: limits.archive,
            capture_storage: limits.saves.capture_storage,
            documents,
            application_limits: limits.application,
        })
    }
    fn vacant(&self) -> Result<usize, NativeServiceError> {
        self.documents
            .iter()
            .position(Option::is_none)
            .ok_or(NativeServiceError::Capacity)
    }
    fn index(&self, id: &NativeDocumentId) -> Result<usize, NativeServiceError> {
        self.documents
            .iter()
            .position(|row| row.as_ref().is_some_and(|row| &row.id == id))
            .ok_or(NativeServiceError::ClosedDocument)
    }
    fn document(&self, id: &NativeDocumentId) -> Result<&ColdDocument, NativeServiceError> {
        self.documents
            .get(self.index(id)?)
            .and_then(Option::as_ref)
            .ok_or(NativeServiceError::ClosedDocument)
    }

    pub fn application(
        &self,
        id: &NativeDocumentId,
    ) -> Result<&ApplicationService<Infallible>, NativeServiceError> {
        Ok(&self.document(id)?.application)
    }

    pub fn snapshot(&self, id: &NativeDocumentId) -> Result<ProjectSnapshot, NativeServiceError> {
        Ok(self.document(id)?.application.read().snapshot().clone())
    }
    pub fn observe(&self, id: &NativeDocumentId) -> Result<SaveObservation, NativeServiceError> {
        let document = self.document(id)?;
        Ok(self.root.files().observe(&id.0, &document.application)?)
    }
    pub fn active_path(
        &self,
        id: &NativeDocumentId,
    ) -> Result<Option<&SavePath>, NativeServiceError> {
        self.document(id)?;
        Ok(self.root.files().active_path(&id.0)?)
    }
    /// Failure retains the document and handle. No queued/active runtime can be
    /// hidden behind these cold handles; live GUI owners need managed retirement.
    pub fn close(
        &mut self,
        id: &NativeDocumentId,
        disposition: CloseDisposition,
    ) -> Result<SaveSessionClosure<NativeFileError>, NativeServiceError> {
        let index = self.index(id)?;
        let document = self.documents[index]
            .as_ref()
            .ok_or(NativeServiceError::ClosedDocument)?;
        document.application.check_close()?;
        let closed = self.root.close(&id.0, &document.application, disposition)?;
        let _closed_document = self.documents[index].take();
        Ok(closed)
    }
}
#[cfg(test)]
mod tests;
