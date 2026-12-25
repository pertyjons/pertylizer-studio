//! Runtime session start, loss and end.
use super::*;

impl<P> CompilationCoordinator<P> {
    /// Observe a later native failure through the same opaque confirmation.
    /// Managed hosts compile complete programs even for Controls requests, so
    /// newer queued/prepared/installing work remains a possible recovery plan.
    pub(in crate::authoring) fn observe_unavailable(
        &mut self,
        notice: ConfirmedActivation,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<RuntimeUnavailabilityDisposition, CoordinatorError> {
        self.check_ticket(&notice.owner.0, notice.session)?;
        if self.ended || self.audible != Some(notice.work) {
            return Ok(RuntimeUnavailabilityDisposition::IgnoredStale);
        }
        validate_diagnostics(diagnostics.as_slice())?;
        self.audible = None;
        self.required_impact = CompileImpact::Plan;
        if self.wanted == Some(notice.work) {
            self.wanted = None;
        }
        self.record_failure(notice.work.revision, diagnostics);
        Ok(RuntimeUnavailabilityDisposition::Observed)
    }
    /// Observe completed host retirement; this is not an audio stop command.
    pub fn observe_session_ended(&mut self) -> Result<(), CoordinatorError> {
        self.check_live()?;
        self.ended = true;
        self.queued = None;
        self.compiling = None;
        self.prepared = None;
        self.installing = None;
        self.audible = None;
        self.wanted = None;
        Ok(())
    }
    /// Restart only after completed retirement, preserving checked session and
    /// request counters and requiring a fresh plan before anything is audible.
    pub fn begin_session(&mut self) -> Result<RuntimeSessionId, CoordinatorError> {
        if !self.ended {
            return Err(CoordinatorError::SessionStillActive);
        }
        let ordinal = self
            .session
            .ordinal
            .0
            .checked_add(1)
            .map(RuntimeSessionOrdinal)
            .ok_or(CoordinatorError::CounterExhausted)?;
        let sequence = self
            .last_sequence
            .0
            .checked_add(1)
            .map(CompilationSequence)
            .ok_or(CoordinatorError::CounterExhausted)?;
        self.session = RuntimeSessionId {
            instance: self.editing.revision().instance(),
            ordinal,
        };
        self.last_sequence = sequence;
        self.ended = false;
        self.required_impact = CompileImpact::Plan;
        let work = Work {
            sequence,
            revision: self.editing.revision(),
            impact: CompileImpact::Plan,
        };
        self.wanted = Some(work);
        self.queued = Some((work, self.editing.clone()));
        self.last_failure = None;
        self.scheduling_failure = None;
        Ok(self.session)
    }
    pub(super) fn check_live(&self) -> Result<(), CoordinatorError> {
        if self.ended {
            Err(CoordinatorError::SessionEnded)
        } else {
            Ok(())
        }
    }
}
