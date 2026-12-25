//! Replaceable cold gesture drafts; no canonical or audible preview publication.
use super::{
    ApplicationCore, AtomicEdit, OperationAdmissionError, OperationDiagnostic, PreparedOperation,
    history::PreparationEpoch,
};
use crate::authoring::revision::{ExpectedRevision, SnapshotLifetime};

/// Application-issued draft with its original optimistic-concurrency boundary.
/// Hosts bound how many drafts they retain, just as for PreparedOperation.
#[derive(Debug)]
#[must_use]
pub struct GestureDraft {
    lifetime: SnapshotLifetime,
    expected: ExpectedRevision,
    origin: super::OperationOrigin,
    epoch: PreparationEpoch,
    prepared: Option<PreparedOperation>,
}
impl GestureDraft {
    pub const fn origin(&self) -> super::OperationOrigin {
        self.origin
    }
    pub const fn expected_revision(&self) -> ExpectedRevision {
        self.expected
    }

    /// End the gesture by yielding its last opaque preparation. The caller must
    /// still use ordinary reservation/publication; this is never an effect receipt.
    pub fn finish(self) -> Result<PreparedOperation, GestureError> {
        self.prepared.ok_or(GestureError::IncompleteUpdate)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GestureError {
    #[error("gesture belongs to another Application owner; draft was not changed")]
    ForeignOwner,
    #[error("latest gesture update could not be admitted; no earlier draft may commit")]
    IncompleteUpdate,
    #[error(transparent)]
    Admission(#[from] OperationAdmissionError),
}

/// Draft readiness, never a claim that any operation was committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureUpdateStatus {
    Prepared,
    Unchanged,
    Refused,
}

#[must_use]
pub struct GestureUpdate<'a> {
    prepared: &'a PreparedOperation,
}
impl GestureUpdate<'_> {
    pub fn status(&self) -> GestureUpdateStatus {
        if !self.prepared.result.diagnostics().is_empty() {
            GestureUpdateStatus::Refused
        } else if self.prepared.change.is_some() {
            GestureUpdateStatus::Prepared
        } else {
            GestureUpdateStatus::Unchanged
        }
    }
    pub fn diagnostics(&self) -> &[OperationDiagnostic] {
        self.prepared.result.diagnostics()
    }
}

impl ApplicationCore {
    /// Admit an empty initial draft. Even an empty finish checks this original
    /// expected revision. Beginning and updating consume ordinary OperationIds.
    pub fn begin_gesture(
        &mut self,
        expected: ExpectedRevision,
    ) -> Result<GestureDraft, OperationAdmissionError> {
        self.begin_gesture_with_origin(expected, super::OperationOrigin::Local)
    }

    pub fn begin_gesture_with_origin(
        &mut self,
        expected: ExpectedRevision,
        origin: super::OperationOrigin,
    ) -> Result<GestureDraft, OperationAdmissionError> {
        let prepared = self.prepare_with_origin(expected, AtomicEdit::new(Vec::new()), origin)?;
        Ok(GestureDraft {
            lifetime: prepared.source().lifetime(),
            expected,
            origin,
            epoch: self.preparation_epoch,
            prepared: Some(prepared),
        })
    }

    /// Replace, rather than append to, the complete pending atomic edit. A
    /// failed latest update cannot fall back to a previously valid value.
    pub fn update_gesture<'a>(
        &mut self,
        draft: &'a mut GestureDraft,
        edit: AtomicEdit,
    ) -> Result<GestureUpdate<'a>, GestureError> {
        if !draft.lifetime.matches(&self.snapshot()) {
            return Err(GestureError::ForeignOwner);
        }
        // Clear before admission so even counter exhaustion invalidates old work.
        draft.prepared = None;
        let prepared = if draft.epoch == self.preparation_epoch {
            self.prepare_with_origin(draft.expected, edit, draft.origin)?
        } else {
            self.prepare_refusal(super::history::stale_preparation(), draft.origin)?
        };
        draft.prepared = Some(prepared);
        match &draft.prepared {
            Some(prepared) => Ok(GestureUpdate { prepared }),
            None => Err(GestureError::IncompleteUpdate),
        }
    }
}

#[cfg(test)]
mod tests;
