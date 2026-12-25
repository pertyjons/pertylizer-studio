//! Cold compilation coordination for one canonical open lifetime.
//!
//! This module owns revision/session bookkeeping, not a compiler or audio owner.
//! A host must confirm activation only after its actual rendered acknowledgement,
//! and end a session only after its actual retirement. No enqueue or successful
//! compilation alone claims audible activation. All methods run off audio; stale
//! prepared candidates may be destroyed here. Live-plan retirement stays with the
//! host's existing owning transfer protocol.

use super::{
    operations::CompileImpact,
    revision::{OpenInstanceId, ProjectRevision, ProjectSnapshot, RevisionOrdinal},
};
use std::sync::Arc;
use thiserror::Error;

mod diagnostics;
pub use diagnostics::*;
mod confirmation;
pub use confirmation::*;

mod activation;
mod identity;
pub use identity::*;
mod observation;
pub use observation::*;
mod session;
mod tickets;
pub use tickets::*;

#[cfg(test)]
mod unavailable_tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Work {
    sequence: CompilationSequence,
    revision: ProjectRevision,
    impact: CompileImpact,
}

struct Prepared<P> {
    work: Work,
    plan: P,
}

/// At most one queued snapshot, one compiler claim, one prepared candidate and
/// one host transfer. Arbitrarily many edits coalesce into the newest request.
/// There is no worker, progress/job API, or callback mutation in this tracker.
#[must_use]
pub struct CompilationCoordinator<P> {
    owner: Arc<()>,
    session: RuntimeSessionId,
    ended: bool,
    editing: ProjectSnapshot,
    last_sequence: CompilationSequence,
    wanted: Option<Work>,
    required_impact: CompileImpact,
    queued: Option<(Work, ProjectSnapshot)>,
    compiling: Option<Work>,
    prepared: Option<Prepared<P>>,
    installing: Option<Work>,
    audible: Option<Work>,
    last_failure: Option<Arc<RuntimeFailure>>,
    // Only counter exhaustion is recorded here. Session/open identity never
    // changes without clearing this field, so its captured ordinal is sufficient.
    scheduling_failure: Option<RevisionOrdinal>,
}
impl<P> CompilationCoordinator<P> {
    #[cfg(test)]
    pub(super) fn exhaust_request_counter_for_test(&mut self) {
        self.last_sequence = CompilationSequence(u64::MAX);
    }
    pub fn new(snapshot: ProjectSnapshot) -> Self {
        let session = RuntimeSessionId {
            instance: snapshot.revision().instance(),
            ordinal: RuntimeSessionOrdinal(1),
        };
        let work = Work {
            sequence: CompilationSequence(1),
            revision: snapshot.revision(),
            impact: CompileImpact::Plan,
        };
        Self {
            owner: Arc::new(()),
            session,
            ended: false,
            editing: snapshot.clone(),
            last_sequence: work.sequence,
            wanted: Some(work),
            required_impact: CompileImpact::Plan,
            queued: Some((work, snapshot)),
            compiling: None,
            prepared: None,
            installing: None,
            audible: None,
            last_failure: None,
            scheduling_failure: None,
        }
    }
    pub fn observation(&self) -> RuntimeObservation {
        RuntimeObservation {
            owner: RuntimeOwnerIdentity(Arc::clone(&self.owner)),
            session: self.session,
            ended: self.ended,
            editing: self.editing.revision(),
            queued: self.queued.as_ref().map(|(work, _)| work.revision),
            compiling: self.compiling.map(|work| work.revision),
            prepared: self
                .prepared
                .as_ref()
                .map(|prepared| prepared.work.revision),
            installing: self.installing.map(|work| work.revision),
            audible: self.audible.map(|work| work.revision),
            audible_sequence: self.audible.map(|work| work.sequence),
            scheduling_deferred: !self.ended
                && self.required_impact != CompileImpact::None
                && self.wanted.is_none(),
            last_failure: self.last_failure.clone(),
            scheduling_failure: self.scheduling_failure,
        }
    }

    /// Infallible observation of an actual same-owner canonical publication.
    /// This path cannot mint counters, allocate or drop a user plan. Stale
    /// prepared plans stay owned until a later cold scheduling/activation call.
    pub(super) fn observe_committed(&mut self, snapshot: ProjectSnapshot, impact: CompileImpact) {
        self.required_impact = self.required_impact.max(impact);
        if impact != CompileImpact::None
            && self.wanted.is_some_and(|work| {
                work.revision != snapshot.revision() || work.impact < self.required_impact
            })
        {
            self.wanted = None;
            self.queued = None;
        }
        self.editing = snapshot;
    }

    /// Publish editing telemetry after the canonical commit, then schedule cold
    /// work. Counter refusal still retains that committed editing revision and
    /// the same instance's old audible plan; it cannot roll back authoring.
    pub fn request(
        &mut self,
        snapshot: ProjectSnapshot,
        impact: CompileImpact,
    ) -> Result<(), CoordinatorError> {
        if !self.editing.shares_lifetime(&snapshot) {
            return Err(CoordinatorError::ForeignLifetime);
        }
        if snapshot.revision().ordinal() < self.editing.revision().ordinal() {
            return Err(CoordinatorError::StaleSnapshot);
        }
        self.observe_committed(snapshot.clone(), impact);
        // A retired runtime does not stop canonical editing. Its next session
        // starts from this latest capture instead of resurrecting old content.
        if self.ended {
            return Ok(());
        }
        let required = self.required_impact;
        if required == CompileImpact::None {
            return Ok(());
        }
        // Editor-only revisions carry the same runtime intent as the pending
        // work. Keep its original revision and failure/activation attribution;
        // repeated view edits must not starve it or implicitly retry a failure.
        if impact == CompileImpact::None && self.wanted.is_some() {
            return Ok(());
        }
        let existing = self.wanted.filter(|work| work.impact >= required);
        if let Some(work) = existing
            && (self.compiling == Some(work)
                || self
                    .queued
                    .as_ref()
                    .is_some_and(|(queued, _)| *queued == work)
                || self
                    .prepared
                    .as_ref()
                    .is_some_and(|prepared| prepared.work == work)
                || self.installing == Some(work))
        {
            return Ok(());
        }
        self.prepared = None; // cold candidate disposal, never a live-plan drop
        let Some(sequence) = self.last_sequence.0.checked_add(1).map(CompilationSequence) else {
            self.queued = None;
            self.wanted = None;
            self.scheduling_failure = Some(snapshot.revision().ordinal());
            return Err(CoordinatorError::CounterExhausted);
        };
        let work = Work {
            sequence,
            revision: snapshot.revision(),
            impact: required,
        };
        self.last_sequence = sequence;
        self.required_impact = required;
        self.wanted = Some(work);
        self.queued = Some((work, snapshot));
        self.scheduling_failure = None;
        Ok(())
    }
    /// Recover a dropped publication scheduling handoff without another edit.
    /// Existing compilation, installation or failure remains explicitly named.
    pub fn resume_scheduling(&mut self) -> Result<(), CoordinatorError> {
        if self.wanted.is_none() && self.required_impact != CompileImpact::None {
            self.request(self.editing.clone(), CompileImpact::None)?;
        }
        Ok(())
    }
    /// Cold stop admission drops only programs that have not entered a host
    /// transfer. Installing tokens and audible truth remain until collection.
    pub(in crate::authoring) fn cancel_queued_for_runtime_end(&mut self) {
        self.queued = None;
        self.prepared = None;
        self.wanted = None;
        self.required_impact = CompileImpact::Plan;
    }
    pub(in crate::authoring) fn queued_runtime_input(
        &self,
    ) -> Result<Option<RuntimeCompilationInput<'_>>, CoordinatorError> {
        self.check_live()?;
        if self.compiling.is_some() {
            return Err(CoordinatorError::CompilationInFlight);
        }
        Ok(self
            .queued
            .as_ref()
            .map(|(work, snapshot)| RuntimeCompilationInput {
                owner: &self.owner,
                session: self.session,
                work,
                snapshot,
            }))
    }
    pub(in crate::authoring) fn discard_stale_runtime_prepared(
        &mut self,
    ) -> Result<(), CoordinatorError> {
        self.check_live()?;
        if self.installing.is_some() {
            return Err(CoordinatorError::ActivationInFlight);
        }
        if self
            .prepared
            .as_ref()
            .is_some_and(|p| self.wanted != Some(p.work))
        {
            self.prepared = None;
        }
        Ok(())
    }
    pub(in crate::authoring) fn prepared_runtime_input(
        &self,
    ) -> Result<Option<RuntimePreparedInput<'_, P>>, CoordinatorError> {
        self.check_live()?;
        if self.installing.is_some() {
            return Err(CoordinatorError::ActivationInFlight);
        }
        Ok(self
            .prepared
            .as_ref()
            .filter(|p| self.wanted == Some(p.work))
            .map(|p| RuntimePreparedInput {
                work: &p.work,
                program: &p.plan,
            }))
    }
    pub fn begin_compilation(&mut self) -> Result<Option<CompilationTicket>, CoordinatorError> {
        self.check_live()?;
        if self.compiling.is_some() {
            return Err(CoordinatorError::CompilationInFlight);
        }
        let Some((work, snapshot)) = self.queued.take() else {
            return Ok(None);
        };
        self.compiling = Some(work);
        Ok(Some(CompilationTicket {
            owner: self.owner.clone(),
            session: self.session,
            work,
            snapshot,
        }))
    }
    /// Results for superseded requests are returned for cold disposal. Invalid
    /// or ended tickets refuse; their uninstalled outcome is also dropped cold.
    pub fn finish_compilation(
        &mut self,
        ticket: CompilationTicket,
        outcome: Result<P, RuntimeDiagnostics>,
    ) -> Result<CompilationCompletion<P>, CoordinatorError> {
        self.check_live()?;
        self.check_ticket(&ticket.owner, ticket.session)?;
        if self.compiling != Some(ticket.work) {
            return Err(CoordinatorError::ForeignTicket);
        }
        self.compiling = None;
        if self.wanted != Some(ticket.work) {
            return Ok(CompilationCompletion::Superseded(outcome));
        }
        match outcome {
            Ok(plan) => {
                self.prepared = Some(Prepared {
                    work: ticket.work,
                    plan,
                });
                Ok(CompilationCompletion::Prepared)
            }
            Err(diagnostics) => {
                self.record_failure(ticket.work.revision, diagnostics);
                Ok(CompilationCompletion::Failed)
            }
        }
    }
    fn check_ticket(
        &self,
        owner: &Arc<()>,
        session: RuntimeSessionId,
    ) -> Result<(), CoordinatorError> {
        if !Arc::ptr_eq(owner, &self.owner) || session != self.session {
            Err(CoordinatorError::ForeignTicket)
        } else {
            Ok(())
        }
    }
    fn record_failure(&mut self, revision: ProjectRevision, diagnostics: RuntimeDiagnostics) {
        self.last_failure = Some(Arc::new(RuntimeFailure {
            session: self.session,
            revision,
            diagnostics,
        }));
    }
}
