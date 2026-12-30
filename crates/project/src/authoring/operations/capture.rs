//! Immutable canonical capture for saving and recovery.
use super::{ApplicationCore, HistoryControlError, HistoryStateId};
use crate::authoring::revision::{ExpectedRevision, ProjectSnapshot, RevisionError};

/// Application-issued canonical content, identity and asset pin. Hosts bound all
/// retained captures and any snapshot clones themselves.
#[derive(Debug)]
#[must_use]
pub struct CanonicalCapture {
    snapshot: ProjectSnapshot,
    state: HistoryStateId,
}
impl CanonicalCapture {
    pub fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub const fn history_state(&self) -> HistoryStateId {
        self.state
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error(transparent)]
    Revision(#[from] RevisionError),
    #[error(transparent)]
    History(#[from] HistoryControlError),
}

impl ApplicationCore {
    pub fn capture(&self, expected: ExpectedRevision) -> Result<CanonicalCapture, CaptureError> {
        self.owner.check_expected(expected)?;
        let snapshot = self.snapshot();
        let state = self.history_state()?;
        Ok(CanonicalCapture { snapshot, state })
    }
}

#[cfg(test)]
mod tests;
