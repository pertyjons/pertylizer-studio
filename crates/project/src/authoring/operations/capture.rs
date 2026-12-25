//! Shared immutable canonical capture; rollback uses ordinary publication.
use super::{
    ApplicationCore, HistoryControlError, HistoryStateId, OperationAdmissionError, OperationOrigin,
    PreparedOperation, history::HistoryMovement, revision_diagnostic,
};
use crate::{
    authoring::revision::{ExpectedRevision, ProjectSnapshot, RevisionError},
    snapshot_storage::{SnapshotStorageBytes, SnapshotStorageError, bytes},
};

/// Application-issued canonical content, identity and asset pin. Hosts bound all
/// retained captures and any snapshot clones independently of this per-pin grant.
#[derive(Debug)]
#[must_use]
pub struct CanonicalCapture {
    snapshot: ProjectSnapshot,
    state: HistoryStateId,
    storage: SnapshotStorageBytes,
}
impl CanonicalCapture {
    pub fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub const fn history_state(&self) -> HistoryStateId {
        self.state
    }
    /// Conservative requested backing, including inline handles without sharing credit.
    pub const fn storage_bytes(&self) -> SnapshotStorageBytes {
        self.storage
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error(transparent)]
    Revision(#[from] RevisionError),
    #[error(transparent)]
    History(#[from] HistoryControlError),
    #[error(transparent)]
    Storage(#[from] SnapshotStorageError),
    #[error("canonical capture exceeds its retained backing grant")]
    StorageLimit,
}

impl ApplicationCore {
    pub fn capture(
        &self,
        expected: ExpectedRevision,
        storage: SnapshotStorageBytes,
    ) -> Result<CanonicalCapture, CaptureError> {
        self.owner.check_expected(expected)?;
        let snapshot = self.snapshot();
        let state = self.history_state()?;
        let required = snapshot
            .retained_storage_bytes()?
            .add(bytes::<CanonicalCapture>(1)?)?;
        if required > storage {
            return Err(CaptureError::StorageLimit);
        }
        Ok(CanonicalCapture {
            snapshot,
            state,
            storage: required,
        })
    }

    pub fn prepare_rollback(
        &mut self,
        expected: ExpectedRevision,
        capture: &CanonicalCapture,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.prepare_rollback_with_origin(expected, capture, OperationOrigin::Local)
    }

    pub fn prepare_rollback_with_origin(
        &mut self,
        expected: ExpectedRevision,
        capture: &CanonicalCapture,
        origin: OperationOrigin,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        let (before, mut result) = self.admit_preparation(origin)?;
        let preparation = (|| {
            self.owner
                .check_expected(expected)
                .map_err(revision_diagnostic)?;
            if !before.shares_lifetime(&capture.snapshot) {
                return Err(super::diagnostic(
                    super::DiagnosticCode::ForeignInstance,
                    super::DiagnosticPath::Candidate,
                    "rollback capture belongs to another open lifetime",
                ));
            }
            if self.history_state().map_err(|_| {
                super::diagnostic(
                    super::DiagnosticCode::InternalFailure,
                    super::DiagnosticPath::History,
                    "current history identity is invalid",
                )
            })? == capture.state
            {
                return Ok(None);
            }
            // The source is already a separately admitted host-owned capture;
            // this preparation retains no extra source owner after construction.
            self.prepare_restoration_change(
                expected,
                &before,
                &mut result,
                &capture.snapshot,
                HistoryMovement::Append,
            )
        })();
        let change = match preparation {
            Ok(change) => change,
            Err(error) => {
                result.diagnostics.push(error);
                None
            }
        };
        Ok(PreparedOperation {
            epoch: self.preparation_epoch,
            before,
            result,
            change,
        })
    }
}

#[cfg(test)]
mod tests;
