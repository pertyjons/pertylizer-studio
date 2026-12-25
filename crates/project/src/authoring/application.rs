//! Serialized application service joining canonical commitment to separately
//! acknowledged runtime preparation. Host methods remain cold and trusted.
use super::{
    compilation::{
        ActivationRequest, ActivationToken, CompilationCompletion, CompilationCoordinator,
        CompilationTicket, CoordinatorError, RuntimeDiagnostics, RuntimeObservation,
        RuntimeSessionId,
    },
    operations::{
        ApplicationCore, AtomicEdit, CommittedChange, OperationAdmissionError, OperationEffect,
        OperationOrigin, OperationReservation, OperationResult, PreparedOperation,
        ReservedOperation,
    },
    revision::{ExpectedRevision, ProjectSnapshot},
};

/// An atomic document outcome plus separately observed runtime state/failure.
/// A failed compile notification never rewrites an actual Complete effect.
#[derive(Debug)]
#[must_use]
pub struct ApplicationOperationResult {
    operation: OperationResult,
    runtime: RuntimeObservation,
    scheduling_failure: Option<CoordinatorError>,
}
impl ApplicationOperationResult {
    pub fn operation(&self) -> &OperationResult {
        &self.operation
    }
    pub fn runtime(&self) -> &RuntimeObservation {
        &self.runtime
    }
    pub fn scheduling_failure(&self) -> Option<&CoordinatorError> {
        self.scheduling_failure.as_ref()
    }
    pub fn into_parts(
        self,
    ) -> (
        OperationResult,
        RuntimeObservation,
        Option<CoordinatorError>,
    ) {
        (self.operation, self.runtime, self.scheduling_failure)
    }
}
#[derive(Debug, Clone)]
#[must_use]
pub struct ApplicationRead {
    snapshot: ProjectSnapshot,
    runtime: RuntimeObservation,
}
impl ApplicationRead {
    /// Match actual canonical open lifetimes, including across revisions. This
    /// readonly predicate does not turn an observation into source authority.
    pub fn same_project_lifetime(&self, snapshot: &ProjectSnapshot) -> bool {
        self.snapshot.shares_lifetime(snapshot)
    }
    pub fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub fn runtime(&self) -> &RuntimeObservation {
        &self.runtime
    }
}

/// One owner serializes frontend mutations and cold host observations. Neither
/// mutable candidate publication nor a mutable revision owner escapes it.
#[must_use]
pub struct ApplicationService<P> {
    core: ApplicationCore,
    compilation: CompilationCoordinator<P>,
}
impl<P> ApplicationService<P> {
    pub(in crate::authoring) fn prepare_refusal(
        &mut self,
        diagnostic: super::operations::OperationDiagnostic,
        origin: OperationOrigin,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.core.prepare_refusal(diagnostic, origin)
    }
    pub fn new(core: ApplicationCore) -> Self {
        let compilation = CompilationCoordinator::new(core.snapshot());
        Self { core, compilation }
    }
    pub fn read(&self) -> ApplicationRead {
        ApplicationRead {
            snapshot: self.core.snapshot(),
            runtime: self.compilation.observation(),
        }
    }
    pub fn preview_connection(
        &self,
        expected: ExpectedRevision,
        connection: super::operations::GraphConnection,
    ) -> Result<super::operations::ConnectionPreview, super::operations::OperationDiagnostic> {
        self.core.preview_connection(expected, connection)
    }
    pub fn history(&self) -> &[CommittedChange] {
        self.core.history()
    }
    /// Reports the history storage charge including reserved entry capacity.
    pub fn retained_history_bytes(&self) -> Option<super::operations::HistoryByteCount> {
        self.core.retained_history_bytes()
    }

    pub fn history_position(&self) -> super::operations::HistoryPosition {
        self.core.history_position()
    }
    pub fn capture(
        &self,
        expected: ExpectedRevision,
        storage: crate::snapshot_storage::SnapshotStorageBytes,
    ) -> Result<super::operations::CanonicalCapture, super::operations::CaptureError> {
        self.core.capture(expected, storage)
    }
    pub fn prepare_rollback(
        &mut self,
        expected: ExpectedRevision,
        capture: &super::operations::CanonicalCapture,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.core.prepare_rollback(expected, capture)
    }
    pub fn prepare_rollback_with_origin(
        &mut self,
        expected: ExpectedRevision,
        capture: &super::operations::CanonicalCapture,
        origin: OperationOrigin,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.core
            .prepare_rollback_with_origin(expected, capture, origin)
    }
    pub fn prepare_asset_collection(
        &self,
        expected: ExpectedRevision,
        limits: super::operations::AssetCollectionLimits,
    ) -> Result<super::operations::AssetCollectionPlan, super::operations::AssetCollectionError>
    {
        self.core.prepare_asset_collection(expected, limits)
    }
    pub fn collect_assets(
        &mut self,
        plan: super::operations::AssetCollectionPlan,
    ) -> super::operations::AssetCollectionOutcome {
        self.core.collect_assets(plan)
    }
    pub fn history_state(
        &self,
    ) -> Result<super::operations::HistoryStateId, super::operations::HistoryControlError> {
        self.core.history_state()
    }
    pub fn trim_history(
        &mut self,
        count: super::operations::HistoryUnitCount,
    ) -> Result<super::operations::HistoryTrimReport, super::operations::HistoryControlError> {
        self.core.trim_history(count)
    }
    pub fn begin_gesture(
        &mut self,
        expected: ExpectedRevision,
    ) -> Result<super::operations::GestureDraft, OperationAdmissionError> {
        self.core.begin_gesture(expected)
    }
    pub fn update_gesture<'a>(
        &mut self,
        draft: &'a mut super::operations::GestureDraft,
        edit: AtomicEdit,
    ) -> Result<super::operations::GestureUpdate<'a>, super::operations::GestureError> {
        self.core.update_gesture(draft, edit)
    }
    /// Undo/redo shares canonical reservation, receipt and runtime scheduling
    /// with ordinary edits. It never mutates the retained transaction records.
    pub fn prepare_history(
        &mut self,
        expected: ExpectedRevision,
        direction: super::operations::HistoryDirection,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.core.prepare_history(expected, direction)
    }
    /// Build an opaque candidate without changing the editing/runtime revision.
    /// Hosts must bound the number of these owned preparations they retain.
    pub fn prepare(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.core.prepare(expected, edit)
    }
    pub fn prepare_with_origin(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
        origin: OperationOrigin,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.core.prepare_with_origin(expected, edit, origin)
    }
    pub fn begin_gesture_with_origin(
        &mut self,
        expected: ExpectedRevision,
        origin: OperationOrigin,
    ) -> Result<super::operations::GestureDraft, OperationAdmissionError> {
        self.core.begin_gesture_with_origin(expected, origin)
    }
    pub fn prepare_history_with_origin(
        &mut self,
        expected: ExpectedRevision,
        direction: super::operations::HistoryDirection,
        origin: OperationOrigin,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.core
            .prepare_history_with_origin(expected, direction, origin)
    }
    pub fn execute_with_origin(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
        origin: OperationOrigin,
    ) -> Result<ApplicationOperationResult, OperationAdmissionError> {
        let prepared = self.prepare_with_origin(expected, edit, origin)?;
        match self.reserve(prepared) {
            ApplicationReservation::Ready(reserved) => Ok(reserved.publish().schedule()),
            ApplicationReservation::Refused(result) => Ok(result),
            ApplicationReservation::Foreign(prepared) => Err(
                OperationAdmissionError::ForeignPreparation(Box::new(prepared)),
            ),
        }
    }
    pub fn reserve(&mut self, prepared: PreparedOperation) -> ApplicationReservation<'_, P> {
        match self.core.reserve(prepared) {
            OperationReservation::Ready(canonical) => {
                ApplicationReservation::Ready(ReservedApplicationOperation {
                    canonical,
                    compilation: &mut self.compilation,
                })
            }
            OperationReservation::Foreign(prepared) => ApplicationReservation::Foreign(prepared),
            OperationReservation::Refused(operation) => {
                ApplicationReservation::Refused(ApplicationOperationResult {
                    operation,
                    runtime: self.compilation.observation(),
                    scheduling_failure: None,
                })
            }
        }
    }
    pub fn execute(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<ApplicationOperationResult, OperationAdmissionError> {
        self.execute_with_origin(expected, edit, OperationOrigin::Local)
    }
    pub fn begin_compilation(&mut self) -> Result<Option<CompilationTicket>, CoordinatorError> {
        self.compilation.begin_compilation()
    }
    pub fn resume_scheduling(&mut self) -> Result<(), CoordinatorError> {
        self.compilation.resume_scheduling()
    }
    pub fn finish_compilation(
        &mut self,
        ticket: CompilationTicket,
        outcome: Result<P, RuntimeDiagnostics>,
    ) -> Result<CompilationCompletion<P>, CoordinatorError> {
        self.compilation.finish_compilation(ticket, outcome)
    }
    pub(in crate::authoring) fn request_runtime_plan(&mut self) -> Result<(), CoordinatorError> {
        self.compilation
            .request(self.core.snapshot(), super::operations::CompileImpact::Plan)
    }
    pub(in crate::authoring) fn cancel_queued_for_runtime_end(&mut self) {
        self.compilation.cancel_queued_for_runtime_end();
    }
    pub(in crate::authoring) fn queued_runtime_input(
        &self,
    ) -> Result<Option<super::compilation::RuntimeCompilationInput<'_>>, CoordinatorError> {
        self.compilation.queued_runtime_input()
    }
    pub(in crate::authoring) fn discard_stale_runtime_prepared(
        &mut self,
    ) -> Result<(), CoordinatorError> {
        self.compilation.discard_stale_runtime_prepared()
    }
    pub(in crate::authoring) fn prepared_runtime_input(
        &self,
    ) -> Result<Option<super::compilation::RuntimePreparedInput<'_, P>>, CoordinatorError> {
        self.compilation.prepared_runtime_input()
    }
    pub(in crate::authoring) fn confirm_bound_activation(
        &mut self,
        token: ActivationToken,
    ) -> Result<super::compilation::ConfirmedActivation, CoordinatorError> {
        self.compilation.confirm_bound_activation(token)
    }
    pub fn reject_adopted_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), CoordinatorError> {
        self.compilation
            .reject_adopted_activation(token, diagnostics)
    }
    pub(in crate::authoring) fn observe_runtime_unavailable(
        &mut self,
        notice: super::compilation::ConfirmedActivation,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<super::compilation::RuntimeUnavailabilityDisposition, CoordinatorError> {
        self.compilation.observe_unavailable(notice, diagnostics)
    }
    pub fn take_activation(&mut self) -> Result<Option<ActivationRequest<P>>, CoordinatorError> {
        self.compilation.take_activation()
    }
    pub fn confirm_activation(&mut self, token: ActivationToken) -> Result<(), CoordinatorError> {
        self.compilation.confirm_activation(token)
    }
    pub fn refuse_activation(
        &mut self,
        token: ActivationToken,
        diagnostics: RuntimeDiagnostics,
    ) -> Result<(), CoordinatorError> {
        self.compilation.refuse_activation(token, diagnostics)
    }
    pub fn observe_session_ended(&mut self) -> Result<(), CoordinatorError> {
        self.compilation.observe_session_ended()
    }
    pub fn begin_session(&mut self) -> Result<RuntimeSessionId, CoordinatorError> {
        self.compilation.begin_session()
    }
}

/// Refusal does not schedule compilation or mint another operation identity.
#[must_use]
pub enum ApplicationReservation<'a, P> {
    Ready(ReservedApplicationOperation<'a, P>),
    Refused(ApplicationOperationResult),
    Foreign(PreparedOperation),
}

/// Canonical reservation only. No coordinator work occurs until after publish.
#[must_use]
pub struct ReservedApplicationOperation<'a, P> {
    canonical: ReservedOperation<'a>,
    compilation: &'a mut CompilationCoordinator<P>,
}
impl<'a, P> ReservedApplicationOperation<'a, P> {
    pub fn proposed_result(&self) -> &OperationResult {
        self.canonical.proposed_result()
    }
    pub(in crate::authoring) fn refuse(
        self,
        diagnostic: super::operations::OperationDiagnostic,
    ) -> ApplicationOperationResult {
        ApplicationOperationResult {
            operation: self.canonical.refuse(diagnostic),
            runtime: self.compilation.observation(),
            scheduling_failure: None,
        }
    }
    /// Infallible canonical movement, with runtime scheduling deliberately deferred.
    pub fn publish(self) -> PublishedApplicationOperation<'a, P> {
        let (operation, snapshot) = self.canonical.publish_captured();
        if operation.effect() == OperationEffect::Complete {
            self.compilation
                .observe_committed(snapshot.clone(), operation.compile_impact());
        }
        let scheduling = OperationScheduling {
            compilation: self.compilation,
            snapshot,
            effect: operation.effect(),
            impact: operation.compile_impact(),
        };
        PublishedApplicationOperation {
            operation,
            scheduling,
        }
    }
}

/// The canonical result is already true and may be retained before any runtime
/// scheduling/public notification. Dropping this owner does not undo that effect.
#[must_use]
pub struct PublishedApplicationOperation<'a, P> {
    operation: OperationResult,
    scheduling: OperationScheduling<'a, P>,
}
impl<'a, P> PublishedApplicationOperation<'a, P> {
    pub fn operation(&self) -> &OperationResult {
        &self.operation
    }
    /// Move the historical result to reserved custody first, then schedule using
    /// the independent token. This introduces no retry or receipt-ledger policy.
    pub fn into_parts(self) -> (OperationResult, OperationScheduling<'a, P>) {
        (self.operation, self.scheduling)
    }
    pub fn schedule(self) -> ApplicationOperationResult {
        let (operation, scheduling) = self.into_parts();
        let outcome = scheduling.schedule();
        ApplicationOperationResult {
            operation,
            runtime: outcome.runtime,
            scheduling_failure: outcome.scheduling_failure,
        }
    }
}

/// Still exclusively borrows the service's coordinator, so no newer operation
/// can overtake this scheduling handoff. Canonical publication already records
/// editing telemetry and the required impact. Dropping the token only defers
/// enqueueing: later edits retain that requirement and cannot activate stale work.
#[must_use]
pub struct OperationScheduling<'a, P> {
    compilation: &'a mut CompilationCoordinator<P>,
    snapshot: ProjectSnapshot,
    effect: OperationEffect,
    impact: super::operations::CompileImpact,
}
impl<P> OperationScheduling<'_, P> {
    /// Current coordinator observation before consuming this deferred handoff.
    pub fn observation(&self) -> RuntimeObservation {
        self.compilation.observation()
    }
    /// Runtime preparation may refuse after a truthful canonical Complete. The
    /// refusal is returned separately and never changes the historical result.
    pub fn schedule(self) -> ApplicationSchedulingOutcome {
        let scheduling_failure = if self.effect == OperationEffect::Complete {
            self.compilation.request(self.snapshot, self.impact).err()
        } else {
            None
        };
        ApplicationSchedulingOutcome {
            runtime: self.compilation.observation(),
            scheduling_failure,
        }
    }
}
#[derive(Debug)]
#[must_use]
pub struct ApplicationSchedulingOutcome {
    runtime: RuntimeObservation,
    scheduling_failure: Option<CoordinatorError>,
}
impl ApplicationSchedulingOutcome {
    pub fn into_parts(self) -> (RuntimeObservation, Option<CoordinatorError>) {
        (self.runtime, self.scheduling_failure)
    }
    pub fn runtime(&self) -> &RuntimeObservation {
        &self.runtime
    }
    pub fn scheduling_failure(&self) -> Option<&CoordinatorError> {
        self.scheduling_failure.as_ref()
    }
}

#[cfg(test)]
mod tests;
