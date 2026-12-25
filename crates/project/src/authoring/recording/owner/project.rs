//! Owned successor construction seals the admitted backend and immutable limits.
use super::*;
use crate::authoring::recording::runtime_storage::{RuntimeStorage, RuntimeStorageHealth};

/// Only build_project_successor can create this retained preparation. No mutable
/// borrow of its owner/backend lets callers substitute larger limits. Abort
/// consumes admission; an arbitrary raw recorder carries no overlap proof.
#[must_use]
pub struct PreparedProjectRecording<P, D: CaptureBackend> {
    pub(in crate::authoring) owner: RecordingOwner<P, D>,
    budget: ProjectOverlapBytes,
    quoted: ProjectOverlapBytes,
    incumbent_owner: Arc<()>,
    incumbent_ledger: RuntimeStorage,
    incumbent_recording: RecordingBytes,
    successor_ledger: RuntimeStorage,
}
impl<P, D: CaptureBackend> PreparedProjectRecording<P, D> {
    pub fn read(&self) -> ApplicationRead {
        self.owner.read()
    }
    pub const fn budget(&self) -> ProjectOverlapBytes {
        self.budget
    }
    pub const fn quoted_bytes(&self) -> ProjectOverlapBytes {
        self.quoted
    }
    pub(in crate::authoring) fn check_incumbent<Q, C: CaptureBackend>(
        &self,
        incumbent: &RecordingOwner<Q, C>,
    ) -> Result<(), RecordingError> {
        incumbent.preflight_replacement_capture()?;
        if !Arc::ptr_eq(&self.incumbent_owner, &incumbent.owner)
            || self.incumbent_recording != incumbent.limits.total_bytes
        {
            return Err(RecordingError::Intent(
                "incumbent changed after project overlap admission",
            ));
        }
        let old = incumbent
            .backend
            .project_runtime_storage()
            .ok_or(RecordingError::Intent(
                "incumbent backend has not qualified its project runtime ledger",
            ))?;
        if !self.incumbent_ledger.shares_ledger(old) {
            return Err(RecordingError::Intent(
                "incumbent changed its admitted runtime ledger",
            ));
        }
        let next = self
            .owner
            .backend
            .project_runtime_storage()
            .ok_or(RecordingError::Intent(
                "successor backend has not qualified its project runtime ledger",
            ))?;
        if !self.successor_ledger.shares_ledger(next) {
            return Err(RecordingError::Intent(
                "successor changed its admitted runtime ledger",
            ));
        }
        let _quote = check_project_ledgers(
            old,
            next,
            incumbent.limits.total_bytes,
            self.owner.limits.total_bytes,
            self.budget,
        )?;
        Ok(())
    }
    /// Consume the checked preparation at the trusted managed handoff. Root
    /// adapters must run check_incumbent under custody immediately beforehand.
    pub(in crate::authoring) fn into_managed_owner(self) -> RecordingOwner<P, D> {
        self.owner
    }
    /// Return actual custody for explicit cancellation/closure. This consumes
    /// the preparation capability; it is never a disposal acknowledgement.
    pub fn abort(self) -> RecordingOwner<P, D> {
        self.owner
    }
}
impl<P, D: CaptureRuntimeBackend<P>> PreparedProjectRecording<P, D> {
    pub fn compile_runtime(
        &mut self,
    ) -> Result<Option<crate::authoring::compilation::CompilationCompletion<P>>, RecordingError>
    {
        self.owner.compile_runtime()
    }
    pub fn prepare_runtime_activation(&mut self) -> Result<bool, RecordingError> {
        self.owner.prepare_runtime_activation()
    }
    pub fn runtime_backend_status(&self) -> &D::RuntimeStatus {
        self.owner.runtime_backend_status()
    }
}

#[derive(thiserror::Error)]
pub enum ProjectRecordingRefusal<P, D: CaptureBackend> {
    #[error("project recorder refused before binding: {reason}")]
    Unbuilt {
        application: ApplicationService<P>,
        backend: D,
        reason: RecordingError,
    },
    #[error("project recorder refused after binding; owner retained: {reason}")]
    Bound {
        owner: RecordingOwner<P, D>,
        reason: RecordingError,
    },
}
impl<P, D: CaptureBackend> std::fmt::Debug for ProjectRecordingRefusal<P, D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (phase, reason) = match self {
            Self::Unbuilt { reason, .. } => ("Unbuilt", reason),
            Self::Bound { reason, .. } => ("Bound", reason),
        };
        f.debug_struct(phase)
            .field("reason", reason)
            .finish_non_exhaustive()
    }
}

impl<P, C: CaptureBackend> RecordingOwner<P, C> {
    fn project_backend_admission<D: CaptureBackend>(
        &self,
        backend: &D,
        limits: RecordingLimits,
        budget: ProjectOverlapBytes,
    ) -> Result<(ProjectOverlapBytes, RuntimeStorage, RuntimeStorage), RecordingError> {
        self.preflight_replacement_capture()?;
        if !backend.managed_runtime() {
            return Err(RecordingError::Intent(
                "project successor needs a managed runtime",
            ));
        }
        let incumbent = self
            .backend
            .project_runtime_storage()
            .ok_or(RecordingError::Intent(
                "incumbent backend has not qualified its project runtime ledger",
            ))?;
        let next = backend
            .project_runtime_storage()
            .ok_or(RecordingError::Intent(
                "successor backend has not qualified its project runtime ledger",
            ))?;
        let quoted = check_project_ledgers(
            incumbent,
            next,
            self.limits.total_bytes,
            limits.total_bytes,
            budget,
        )?;
        Ok((quoted, next.clone(), incumbent.clone()))
    }
    /// Early ordinary preflight only. The owned constructor repeats admission
    /// with the actual held backend/limits; this grants no handoff capability.
    pub(in crate::authoring) fn preflight_project_backend<D: CaptureBackend>(
        &self,
        backend: &D,
        limits: RecordingLimits,
        budget: ProjectOverlapBytes,
    ) -> Result<(), RecordingError> {
        let _checked = self.project_backend_admission(backend, limits, budget)?;
        Ok(())
    }
    /// Own the exact successor application/backend/limits from admission through
    /// construction. The sealed result cannot swap those owners after the quote.
    /// Both complete recording/native ceilings fit budget; canonical document,
    /// history, source/report and file metadata retain their separate grants.
    pub fn build_project_successor<Q, D: CaptureBackend>(
        &self,
        application: ApplicationService<Q>,
        backend: D,
        limits: RecordingLimits,
        budget: ProjectOverlapBytes,
    ) -> Result<PreparedProjectRecording<Q, D>, Box<ProjectRecordingRefusal<Q, D>>> {
        let preflight = self.project_backend_admission(&backend, limits, budget);
        let (quoted, admitted_ledger, incumbent_ledger) = match preflight {
            Ok(value) => value,
            Err(reason) => {
                return Err(Box::new(ProjectRecordingRefusal::Unbuilt {
                    application,
                    backend,
                    reason,
                }));
            }
        };
        let owner = match RecordingOwner::new(application, backend, limits) {
            Ok(owner) => owner,
            Err(refusal) => {
                let RecordingBuildError {
                    application,
                    backend,
                    reason,
                } = *refusal;
                return Err(Box::new(ProjectRecordingRefusal::Unbuilt {
                    application,
                    backend,
                    reason,
                }));
            }
        };
        // A misbehaving bind cannot silently substitute an unadmitted ledger.
        // Retain the actual bound owner if this trusted-adapter contract fails.
        if !owner
            .backend
            .project_runtime_storage()
            .is_some_and(|actual| admitted_ledger.shares_ledger(actual))
        {
            return Err(Box::new(ProjectRecordingRefusal::Bound {
                owner,
                reason: RecordingError::Intent(
                    "successor changed its admitted runtime ledger during binding",
                ),
            }));
        }
        if let Err(reason) = check_project_ledgers(
            &incumbent_ledger,
            &admitted_ledger,
            self.limits.total_bytes,
            owner.limits.total_bytes,
            budget,
        ) {
            return Err(Box::new(ProjectRecordingRefusal::Bound { owner, reason }));
        }
        if let Err(reason) = owner.preflight_replacement_successor() {
            return Err(Box::new(ProjectRecordingRefusal::Bound { owner, reason }));
        }
        Ok(PreparedProjectRecording {
            owner,
            budget,
            quoted,
            incumbent_owner: Arc::clone(&self.owner),
            incumbent_ledger,
            incumbent_recording: self.limits.total_bytes,
            successor_ledger: admitted_ledger,
        })
    }
}

pub(in crate::authoring::recording) fn check_project_ledgers(
    incumbent: &RuntimeStorage,
    successor: &RuntimeStorage,
    old_recording: RecordingBytes,
    new_recording: RecordingBytes,
    budget: ProjectOverlapBytes,
) -> Result<ProjectOverlapBytes, RecordingError> {
    if incumbent.shares_ledger(successor) {
        return Err(RecordingError::Intent(
            "project replacement needs separate runtime ledgers",
        ));
    }
    if incumbent.snapshot().health != RuntimeStorageHealth::Healthy
        || successor.snapshot().health != RuntimeStorageHealth::Healthy
    {
        return Err(RecordingError::Intent(
            "project runtime ledger is not healthy",
        ));
    }
    let required = old_recording
        .as_u64()
        .checked_add(new_recording.as_u64())
        .and_then(|bytes| bytes.checked_add(incumbent.limits().bytes.as_u64()))
        .and_then(|bytes| bytes.checked_add(successor.limits().bytes.as_u64()))
        .ok_or(RecordingError::Capacity(
            "project runtime overlap arithmetic",
        ))?;
    if required > budget.as_u64() {
        return Err(RecordingError::Capacity(
            "project runtime overlap byte grant",
        ));
    }
    Ok(ProjectOverlapBytes::new(required))
}
