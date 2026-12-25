//! Dispose of captures, install successors and close the owner.
use super::*;

impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    pub fn install_successor(
        &mut self,
        previous: &ResultBinding,
        next: AttemptCapability,
        draft: <B::Context as RecordingContext>::Draft,
    ) -> Result<AttemptCapability, RecordingError> {
        let index = self.index(previous.attempt.capture())?;
        let row = self.row(index)?;
        if next.capture != previous.attempt.capture
            || next.ordinal
                != previous
                    .attempt
                    .ordinal
                    .checked_add(1)
                    .ok_or(RecordingError::CounterExhausted)?
        {
            return Err(RecordingError::Acknowledgement);
        }
        if row.attempt == next && row.transition.as_ref() == Some(previous) {
            return if row.draft.as_ref() == Some(&draft) {
                Ok(next)
            } else {
                Err(RecordingError::PayloadMismatch)
            };
        }
        if previous.attempt.ordinal < row.attempt.ordinal {
            return Err(RecordingError::Expired);
        }
        if row.attempt != previous.attempt
            || row.result.as_ref().map(OperationResult::id) != Some(previous.operation)
            || !row.result_ack
        {
            return Err(RecordingError::Acknowledgement);
        }
        if row
            .result
            .as_ref()
            .is_none_or(|result| result.effect() != OperationEffect::None)
        {
            return Err(RecordingError::Intent("successful capture is terminal"));
        }
        validate_attempt(row, &draft, false)?;
        draft_pins(row, &draft, self.limits.pinned_bytes)?;
        let row = self.row_mut(index)?;
        row.attempt = next.clone();
        row.transition = Some(previous.clone());
        row.draft = Some(draft);
        row.result = None;
        row.result_ack = false;
        row.prepared = None;
        row.prepared_quality = None;
        row.projection = None;
        row.scheduling_failure = None;
        row.admission_refused = false;
        Ok(next)
    }
    pub fn disposal_status(
        &self,
        identity: &DisposalIdentity,
    ) -> Result<RetainedStatus, RecordingError> {
        let index = self.slot_index(&identity.capture)?;
        let slot = &self.slots[index];
        if slot.disposed.as_ref() == Some(identity) {
            Ok(RetainedStatus::Resolved)
        } else if let Some(row) = &slot.row {
            Ok(status(row))
        } else {
            Err(RecordingError::Expired)
        }
    }
    pub fn dispose(
        &mut self,
        identity: &DisposalIdentity,
    ) -> Result<RetainedStatus, RecordingError> {
        let index = self.slot_index(&identity.capture)?;
        if self.slots[index].disposed.as_ref() == Some(identity) {
            return Ok(RetainedStatus::Resolved);
        }
        self.refresh(index)?;
        let row = self.row(index)?;
        if row.prepared.is_some()
            || row.result.is_some() && !row.result_ack
            || row.quality_ack != Some(row.version)
            || !row.observation.sources_quiescent
            || self.backend.has_active_capture()
        {
            return Err(RecordingError::Unresolved);
        }
        let (take, observation, charge) = (row.take, row.observation, row.charge);
        self.backend.discard(take, observation)?;
        self.slots[index].row = None;
        self.slots[index].disposed = Some(identity.clone());
        self.charged -= charge;
        Ok(RetainedStatus::Resolved)
    }
    pub fn can_close(&self) -> Result<(), RecordingError> {
        let current = self.application.read();
        if (self.backend.managed_runtime() && current.runtime().has_runtime_claims())
            || !self.backend.runtime_release_ready(&current)?
            || self.slots.iter().any(|slot| slot.row.is_some())
            || self.backend.retained_count().get() != 0
            || self.backend.has_active_capture()
        {
            Err(RecordingError::Unresolved)
        } else {
            Ok(())
        }
    }
    /// Fence capture custody before a managed project-lifetime replacement.
    /// Runtime claims themselves are resolved by managed retirement afterwards.
    pub(in crate::authoring) fn preflight_replacement_capture(&self) -> Result<(), RecordingError> {
        if !self.backend.managed_runtime() {
            return Err(RecordingError::Intent(
                "project replacement requires a managed runtime",
            ));
        }
        if self.slots.iter().any(|slot| slot.row.is_some())
            || self.backend.retained_count().get() != 0
            || self.backend.has_active_capture()
        {
            return Err(RecordingError::Unresolved);
        }
        Ok(())
    }
    pub(in crate::authoring) fn preflight_replacement_successor(
        &self,
    ) -> Result<(), RecordingError> {
        self.preflight_replacement_capture()?;
        if self.backend.runtime_ending() {
            return Err(RecordingError::Intent(
                "successor runtime is already ending",
            ));
        }
        Ok(self
            .backend
            .preflight_project_successor(&self.application.read())?)
    }
    /// Supported close returns the unresolved owner rather than dropping custody.
    pub fn close(self) -> RecordingClose<P, B> {
        match self.release_with_reason() {
            RecordingRelease::Closed {
                application,
                backend,
            } => RecordingClose::Closed {
                application,
                backend,
            },
            RecordingRelease::Retained { owner, .. } => RecordingClose::Retained(owner),
        }
    }
    pub(in crate::authoring) fn release_with_reason(self) -> RecordingRelease<P, B> {
        match self.can_close() {
            Ok(()) => RecordingRelease::Closed {
                application: self.application,
                backend: self.backend,
            },
            Err(reason) => RecordingRelease::Retained {
                owner: self,
                reason,
            },
        }
    }
}
