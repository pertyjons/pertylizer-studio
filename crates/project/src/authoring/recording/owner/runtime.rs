//! Runtime work remains reachable while the serial owner retains take custody.
use super::*;
use crate::authoring::compilation::{
    ActivationRequest, ActivationToken, CompilationCompletion, CompilationTicket,
    RuntimeDiagnostics, RuntimeSessionId,
};

impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    fn require_external_activation(&self) -> Result<(), RecordingError> {
        if self.backend.managed_runtime() {
            Err(RecordingError::Intent(
                "managed hosts activate only through backend preparation and collection",
            ))
        } else {
            Ok(())
        }
    }
    /// Immutable application access permits canonical job capture. It exposes no
    /// mutable revision authority or bypass around recording serialization.
    pub fn application(&self) -> &ApplicationService<P> {
        &self.application
    }
    pub fn begin_compilation(&mut self) -> Result<Option<CompilationTicket>, RecordingError> {
        if self.backend.managed_runtime() {
            return Err(RecordingError::Intent(
                "managed hosts compile only through compile_runtime",
            ));
        }
        self.backend.runtime_admission_ready()?;
        Ok(self.application.begin_compilation()?)
    }
    pub fn finish_compilation(
        &mut self,
        ticket: CompilationTicket,
        outcome: Result<P, RuntimeDiagnostics>,
    ) -> Result<CompilationCompletion<P>, RecordingError> {
        if self.backend.managed_runtime() {
            return Err(RecordingError::Intent(
                "managed hosts compile only through compile_runtime",
            ));
        }
        Ok(self.application.finish_compilation(ticket, outcome)?)
    }
    pub fn take_activation(&mut self) -> Result<Option<ActivationRequest<P>>, RecordingError> {
        self.require_external_activation()?;
        self.backend.runtime_admission_ready()?;
        Ok(self.application.take_activation()?)
    }
    pub fn confirm_activation(&mut self, token: ActivationToken) -> Result<(), RecordingError> {
        self.require_external_activation()?;
        Ok(self.application.confirm_activation(token)?)
    }
    pub fn refuse_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), RecordingError> {
        self.require_external_activation()?;
        Ok(self.application.refuse_activation(token, diagnostics)?)
    }
    /// External trusted hosts report a failure after physical adoption through
    /// this path; the old audible claim is no longer known to be valid.
    pub fn reject_adopted_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), RecordingError> {
        self.require_external_activation()?;
        Ok(self
            .application
            .reject_adopted_activation(token, diagnostics)?)
    }
    pub fn resume_scheduling(&mut self) -> Result<(), CoordinatorError> {
        self.application.resume_scheduling()
    }
    pub fn observe_session_ended(&mut self) -> Result<(), RecordingError> {
        if (self.backend.managed_runtime()
            && self.application.read().runtime().installing().is_some())
            || !self.backend.runtime_end_ready()?
        {
            return Err(RecordingError::Unresolved);
        }
        self.application.observe_session_ended()?;
        self.backend.runtime_session_ended(&self.application.read());
        Ok(())
    }
    /// A new session cannot silently replace the retained capture interpretation.
    pub fn begin_session(&mut self) -> Result<RuntimeSessionId, RecordingError> {
        self.can_close()?;
        self.backend
            .preflight_runtime_bind(&self.application.read())?;
        let session = self.application.begin_session()?;
        self.backend.bind_runtime(&self.application.read());
        Ok(session)
    }
}

impl<P, B: CaptureRuntimeBackend<P>> RecordingOwner<P, B> {
    fn require_managed_runtime(&self) -> Result<(), RecordingError> {
        if self.backend.managed_runtime() {
            Ok(())
        } else {
            Err(RecordingError::Intent(
                "backend has not enabled managed runtime",
            ))
        }
    }
    /// Explicitly recompile the actual current canonical plan, without changing
    /// authoring or reusing an earlier compilation sequence.
    pub fn request_runtime_plan(&mut self) -> Result<(), RecordingError> {
        self.require_managed_runtime()?;
        self.backend.runtime_admission_ready()?;
        Ok(self.application.request_runtime_plan()?)
    }
    /// Serial cold compile: reserve against the actual queued snapshot before
    /// consuming work or invoking the private compiler. No grant escapes.
    pub fn compile_runtime(&mut self) -> Result<Option<CompilationCompletion<P>>, RecordingError> {
        self.require_managed_runtime()?;
        self.backend.runtime_admission_ready()?;
        let Some(input) = self.application.queued_runtime_input()? else {
            return Ok(None);
        };
        let reservation = self.backend.reserve_compilation(input)?;
        let Some(ticket) = self.application.begin_compilation()? else {
            return Ok(None);
        };
        let outcome = match reservation {
            RuntimeReservation::Reserved(grant) => self.backend.compile_runtime(&ticket, grant),
            RuntimeReservation::Refused(diagnostics) => Err(diagnostics),
        };
        Ok(Some(self.application.finish_compilation(ticket, outcome)?))
    }
    pub fn prepare_runtime_activation(&mut self) -> Result<bool, RecordingError> {
        self.require_managed_runtime()?;
        self.backend.runtime_admission_ready()?;
        self.application.discard_stale_runtime_prepared()?;
        let current = self.application.read();
        let Some(input) = self.application.prepared_runtime_input()? else {
            return Ok(false);
        };
        let reservation = self.backend.reserve_activation(input, &current)?;
        let Some(request) = self.application.take_activation()? else {
            return Ok(false);
        };
        let grant = match reservation {
            RuntimeReservation::Reserved(grant) => grant,
            RuntimeReservation::Refused(diagnostics) => {
                let (_, token) = request.into_parts();
                self.application.refuse_activation(token, diagnostics)?;
                return Ok(false);
            }
        };
        let current = self.application.read();
        match self.backend.prepare_runtime(request, grant, &current) {
            Ok(()) => Ok(true),
            Err(refusal) => {
                let (_, token) = refusal.request.into_parts();
                match self
                    .application
                    .refuse_activation(token, refusal.diagnostics)
                {
                    Ok(()) => Ok(false),
                    Err(error) => {
                        self.backend.runtime_confirmation_failed(&error, None);
                        Err(error.into())
                    }
                }
            }
        }
    }
    pub fn render_runtime(&mut self, input: B::RenderInput<'_>) -> B::RenderReceipt {
        self.backend.render_runtime(input)
    }
    pub fn runtime_backend_status(&self) -> &B::RuntimeStatus {
        self.backend.runtime_status()
    }
    pub fn request_runtime_end(&mut self) -> Result<(), RecordingError> {
        self.require_managed_runtime()?;
        if self.application.read().runtime().is_ended() {
            return Err(CoordinatorError::SessionEnded.into());
        }
        self.backend.request_runtime_end()?;
        self.application.cancel_queued_for_runtime_end();
        Ok(())
    }
    pub fn collect_runtime(&mut self) -> Result<RuntimeCollectionReply, RecordingError> {
        self.require_managed_runtime()?;
        let outcome = match self.backend.collect_runtime() {
            RuntimeCollection::Pending => Ok(RuntimeCollectionStatus::Pending),
            RuntimeCollection::Unavailable(notice, diagnostics) => self
                .application
                .observe_runtime_unavailable(notice, diagnostics)
                .map(RuntimeCollectionStatus::Unavailable),
            RuntimeCollection::Applied(token, grant) => {
                match self.application.confirm_bound_activation(token) {
                    Ok(notice) => match self.backend.runtime_confirmed(notice, grant) {
                        RuntimeConfirmation::Qualified => Ok(RuntimeCollectionStatus::Applied(
                            RuntimeQualification::Qualified,
                        )),
                        RuntimeConfirmation::Unqualified(notice, diagnostics) => self
                            .application
                            .observe_runtime_unavailable(notice, diagnostics)
                            .map(|_| {
                                RuntimeCollectionStatus::Applied(RuntimeQualification::Unqualified)
                            }),
                    },
                    Err(error) => {
                        self.backend
                            .runtime_confirmation_failed(&error, Some(grant));
                        return Err(error.into());
                    }
                }
            }
            RuntimeCollection::RefusedBeforeAdoption(token, diagnostics) => self
                .application
                .refuse_activation(token, diagnostics)
                .map(|()| RuntimeCollectionStatus::Refused),
            RuntimeCollection::RefusedAfterAdoption(token, diagnostics) => self
                .application
                .reject_adopted_activation(token, diagnostics)
                .map(|()| RuntimeCollectionStatus::Refused),
        };
        let status = match outcome {
            Ok(status) => status,
            Err(error) => {
                self.backend.runtime_confirmation_failed(&error, None);
                return Err(error.into());
            }
        };
        let end = if !self.backend.runtime_ending() {
            RuntimeEndProgress::NotRequested
        } else if self.application.read().runtime().installing().is_some() {
            RuntimeEndProgress::Pending
        } else {
            match self.backend.runtime_end_ready() {
                Ok(false) => RuntimeEndProgress::Pending,
                Ok(true) => match self.observe_session_ended() {
                    Ok(()) => RuntimeEndProgress::Ended,
                    Err(error) => RuntimeEndProgress::Refused(error),
                },
                Err(error) => RuntimeEndProgress::Refused(error.into()),
            }
        };
        Ok(RuntimeCollectionReply {
            activation: status,
            end,
        })
    }
}
