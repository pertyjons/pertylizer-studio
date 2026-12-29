//! Runtime work remains reachable while the serial owner retains take custody.
use super::*;
use crate::authoring::compilation::{
    ActivationRequest, ActivationToken, CompilationCompletion, CompilationTicket,
    RuntimeDiagnostics, RuntimeSessionId,
};

impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    /// Immutable application access permits canonical job capture. It exposes no
    /// mutable revision authority or bypass around recording serialization.
    pub fn application(&self) -> &ApplicationService<P> {
        &self.application
    }
    pub fn begin_compilation(&mut self) -> Result<Option<CompilationTicket>, RecordingError> {
        Ok(self.application.begin_compilation()?)
    }
    pub fn finish_compilation(
        &mut self,
        ticket: CompilationTicket,
        outcome: Result<P, RuntimeDiagnostics>,
    ) -> Result<CompilationCompletion<P>, RecordingError> {
        Ok(self.application.finish_compilation(ticket, outcome)?)
    }
    pub fn take_activation(&mut self) -> Result<Option<ActivationRequest<P>>, RecordingError> {
        Ok(self.application.take_activation()?)
    }
    pub fn confirm_activation(&mut self, token: ActivationToken) -> Result<(), RecordingError> {
        Ok(self.application.confirm_activation(token)?)
    }
    pub fn refuse_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), RecordingError> {
        Ok(self.application.refuse_activation(token, diagnostics)?)
    }
    /// External trusted hosts report a failure after physical adoption through
    /// this path; the old audible claim is no longer known to be valid.
    pub fn reject_adopted_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), RecordingError> {
        Ok(self
            .application
            .reject_adopted_activation(token, diagnostics)?)
    }
    pub fn resume_scheduling(&mut self) -> Result<(), CoordinatorError> {
        self.application.resume_scheduling()
    }
    pub fn observe_session_ended(&mut self) -> Result<(), RecordingError> {
        self.application.observe_session_ended()?;
        Ok(())
    }
    /// A new session cannot silently replace the retained capture interpretation.
    pub fn begin_session(&mut self) -> Result<RuntimeSessionId, RecordingError> {
        self.can_close()?;
        Ok(self.application.begin_session()?)
    }
}
