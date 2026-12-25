//! Take, confirm and refuse prepared activations.
use super::*;

impl<P> CompilationCoordinator<P> {
    pub fn take_activation(&mut self) -> Result<Option<ActivationRequest<P>>, CoordinatorError> {
        self.discard_stale_runtime_prepared()?;
        let Some(prepared) = self.prepared.take() else {
            return Ok(None);
        };
        self.installing = Some(prepared.work);
        Ok(Some(ActivationRequest {
            token: ActivationToken {
                owner: self.owner.clone(),
                session: self.session,
                work: prepared.work,
            },
            plan: prepared.plan,
        }))
    }
    /// The host calls this after the actual callback/renderer acknowledgement,
    /// including any transition/fade completion required by its existing owner.
    pub fn confirm_activation(&mut self, token: ActivationToken) -> Result<(), CoordinatorError> {
        self.check_activation(&token)?;
        self.installing = None;
        self.audible = Some(token.work);
        if self.wanted == Some(token.work) {
            self.required_impact = CompileImpact::None;
        }
        Ok(())
    }
    pub(in crate::authoring) fn confirm_bound_activation(
        &mut self,
        token: ActivationToken,
    ) -> Result<ConfirmedActivation, CoordinatorError> {
        let work = token.work;
        let session = token.session;
        self.confirm_activation(token)?;
        Ok(ConfirmedActivation {
            owner: RuntimeOwnerIdentity(Arc::clone(&self.owner)),
            session,
            work,
        })
    }
    /// Physical adoption invalidated the old sound. Unlike a pre-adoption
    /// refusal, this clears the audible claim and requires a full new plan.
    pub fn reject_adopted_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), CoordinatorError> {
        self.check_activation(&token)?;
        validate_diagnostics(diagnostics.as_slice())?;
        self.installing = None;
        self.audible = None;
        self.required_impact = CompileImpact::Plan;
        if self
            .wanted
            .is_some_and(|work| work == token.work || work.impact < CompileImpact::Plan)
        {
            self.wanted = None;
            self.queued = None;
            self.prepared = None;
        }
        self.record_failure(token.work.revision, diagnostics);
        Ok(())
    }
    /// Host admission or delivery failure never clears the old audible revision.
    pub fn refuse_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), CoordinatorError> {
        self.check_activation(&token)?;
        self.installing = None;
        self.record_failure(token.work.revision, diagnostics);
        Ok(())
    }
    fn check_activation(&self, token: &ActivationToken) -> Result<(), CoordinatorError> {
        self.check_live()?;
        self.check_ticket(&token.owner, token.session)?;
        if self.installing != Some(token.work) {
            Err(CoordinatorError::ForeignTicket)
        } else {
            Ok(())
        }
    }
}
