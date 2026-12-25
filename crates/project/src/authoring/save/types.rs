use crate::{
    authoring::{
        operations::{CanonicalCapture, CaptureError, HistoryControlError, HistoryStateId},
        revision::ProjectRevision,
    },
    snapshot_storage::{SnapshotStorageBytes, SnapshotStorageError, bytes},
};
use std::{
    collections::TryReserveError,
    path::{Path, PathBuf},
    sync::Arc,
};

mod error;
pub use error::*;
mod identity;
pub use identity::*;
mod publication;
pub use publication::*;
mod recovery;
pub use recovery::*;

/// Cold trusted filesystem authority. Manual Err means no replacement; a
/// post-replacement failure returns ProjectWriteOutcome instead. Recovery has
/// its own explicit uncertain outcome and does not inherit that assertion.
/// Recovery capabilities own their backend storage and lifetime locks. All
/// mutations validate the exact observed head or uncertainty set under those
/// locks. The model never discovers or retires a line by original path.
pub trait SaveBackend: Sized {
    type Error: std::error::Error + 'static;
    type RecoveryLine;
    type RecoveryHead;
    fn recovery_policy(&self) -> RecoveryPolicy {
        RecoveryPolicy::Enabled
    }
    /// This policy applies even when recovery operations are disabled. It must
    /// reject reserved cache destinations without reading heads or taking locks.
    fn admit_project_path(&mut self, path: &SavePath) -> Result<(), Self::Error>;
    fn offered_recovery(&mut self) -> BackendRecoveryDiscovery<Self>;
    fn load_project(&mut self, path: &SavePath) -> Result<LoadedProject, Self::Error>;
    fn load_recovery(
        &mut self,
        line: &Self::RecoveryLine,
        head: &Self::RecoveryHead,
        mode: RecoveryOpenMode,
    ) -> Result<RecoveryRead<Self::Error>, Self::Error>;
    fn normalize_destination(
        &mut self,
        capture: &CanonicalCapture,
        requested: &SavePath,
    ) -> Result<SavePath, Self::Error>;
    fn same_destination(&mut self, left: &SavePath, right: &SavePath) -> Result<bool, Self::Error>;
    fn write_project(
        &mut self,
        destination: &SavePath,
        capture: &CanonicalCapture,
        _witness: DestinationWitness,
    ) -> Result<ProjectWriteOutcome<Self::Error>, Self::Error>;
    /// Publish only the validated projected bytes. An unsupported adapter
    /// refuses before writing; it cannot substitute the original capture.
    fn write_portable(
        &mut self,
        _destination: &SavePath,
        _image: &crate::sampling::PreparedPortableProject,
    ) -> Result<Option<ProjectWriteOutcome<Self::Error>>, Self::Error> {
        Ok(None)
    }
    /// Allocates a fresh independent line, never an inherited path-wide slot.
    /// Partial allocation failures must not create a new line on every timer tick.
    /// Only a refusal known to have created no persistent entry may retry automatically.
    fn recovery_allocation_retryable(&self, _error: &Self::Error) -> bool {
        false
    }
    /// Materialize the session's pre-minted identity. An existing directory is
    /// never adopted as a successful new allocation, including after failure.
    fn new_recovery_line(
        &mut self,
        seed: RecoveryLineSeed,
    ) -> Result<Self::RecoveryLine, Self::Error>;
    fn write_recovery(
        &mut self,
        line: &Self::RecoveryLine,
        head: Option<&Self::RecoveryHead>,
        original: Option<&SavePath>,
        base: Option<crate::format::PublicationId>,
        capture: &CanonicalCapture,
    ) -> Result<RecoveryMutation<Self::RecoveryHead, Self::Error>, Self::Error>;
    fn retire_recovery(
        &mut self,
        line: &Self::RecoveryLine,
        head: &Self::RecoveryHead,
    ) -> Result<RecoveryMutation<Self::RecoveryHead, Self::Error>, Self::Error>;
}
