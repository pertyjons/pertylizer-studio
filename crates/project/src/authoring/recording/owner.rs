//! Bounded serial registry; no callback owns this cold service.
use super::{backend::*, context::RecordingContext, types::*};
use crate::authoring::{
    application::{ApplicationOperationResult, ApplicationRead, ApplicationService},
    compilation::{CoordinatorError, RuntimeObservation},
    operations::{
        AtomicEdit, OperationDiagnostic, OperationEffect, OperationId, OperationResult,
        PreparedOperation,
    },
    revision::ExpectedRevision,
};
use std::sync::Arc;
pub(in crate::authoring::recording) mod project;
pub use project::*;

mod acknowledgement;
mod arming;
mod disposal;
mod rows;
use rows::*;

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct ResultBinding {
    pub(super) attempt: AttemptCapability,
    pub(super) operation: OperationId,
}
impl ResultBinding {
    pub fn attempt(&self) -> &AttemptCapability {
        &self.attempt
    }
    pub const fn operation(&self) -> OperationId {
        self.operation
    }
}
#[derive(Debug, Clone, Copy)]
pub struct CurrentQuality<Q> {
    pub version: QualityVersion,
    pub observation: BackendObservation<Q>,
}
pub struct CaptureListing<'a, B: CaptureBackend> {
    pub capture: CaptureCapability,
    pub attempt: AttemptCapability,
    pub arm: &'a B::Context,
    pub status: RetainedStatus,
    pub quality: CurrentQuality<B::Quality>,
    pub admission_refused: bool,
    pub result_binding: Option<ResultBinding>,
    pub quality_observation_failure: Option<&'a OperationDiagnostic>,
}
pub struct CommitReply<'a, B: CaptureBackend> {
    pub binding: ResultBinding,
    pub historical: &'a OperationResult,
    pub quality: CurrentQuality<B::Quality>,
    pub projection: Option<&'a <B::Context as RecordingContext>::Projection>,
    pub original_tempo_differs: bool,
    pub scheduling_failure: Option<&'a CoordinatorError>,
    pub runtime: RuntimeObservation,
    /// If present, `quality` is the last successful observation. Historical
    /// results remain readable and independently acknowledgeable.
    pub quality_observation_failure: Option<&'a OperationDiagnostic>,
}
#[must_use]
pub struct RecordingOwner<P, B: CaptureBackend> {
    application: ApplicationService<P>,
    backend: B,
    owner: Arc<()>,
    limits: RecordingLimits,
    slots: Vec<Slot<B>>,
    last_generation: u64,
    charged: u64,
}
#[derive(thiserror::Error)]
#[error("recording owner preparation refused: {reason}")]
pub struct RecordingBuildError<P, B: CaptureBackend> {
    pub reason: RecordingError,
    pub application: ApplicationService<P>,
    pub backend: B,
}
impl<P, B: CaptureBackend> std::fmt::Debug for RecordingBuildError<P, B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordingBuildError")
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}
pub enum RecordingClose<P, B: CaptureBackend> {
    Closed {
        application: ApplicationService<P>,
        backend: B,
    },
    Retained(RecordingOwner<P, B>),
}
pub(in crate::authoring) enum RecordingRelease<P, B: CaptureBackend> {
    Closed {
        application: ApplicationService<P>,
        backend: B,
    },
    Retained {
        owner: RecordingOwner<P, B>,
        reason: RecordingError,
    },
}
impl<P, B: CaptureBackend> RecordingOwner<P, B> {
    /// Failure returns both owners; it cannot silently destroy existing custody.
    pub fn new(
        application: ApplicationService<P>,
        mut backend: B,
        limits: RecordingLimits,
    ) -> Result<Self, Box<RecordingBuildError<P, B>>> {
        let current = application.read();
        if backend.managed_runtime() && current.runtime().has_runtime_claims() {
            return Err(Box::new(RecordingBuildError {
                reason: RecordingError::Intent(
                    "managed construction requires an idle or ended coordinator",
                ),
                application,
                backend,
            }));
        }
        if let Err(error) = backend.preflight_runtime_bind(&current) {
            return Err(Box::new(RecordingBuildError {
                reason: error.into(),
                application,
                backend,
            }));
        }
        let bytes = limits
            .rows
            .get()
            .checked_mul(size_of::<Slot<B>>())
            .and_then(|n| n.checked_add(size_of::<Self>()))
            // The private owner Arc<()> has no payload, only two counters.
            .and_then(|n| n.checked_add(size_of::<[std::sync::atomic::AtomicUsize; 2]>()))
            .and_then(|n| u64::try_from(n).ok())
            .and_then(|n| n.checked_add(backend.base_bytes().as_u64()));
        let invalid = if backend.retained_count().get() != 0 || backend.has_active_capture() {
            Some(RecordingError::Unresolved)
        } else if limits.rows.get() == 0
            || limits.receipt_bytes.as_u64() < 2048
            || bytes.is_none_or(|n| n > limits.total_bytes.as_u64())
        {
            Some(RecordingError::Capacity(
                "registry or minimum refusal receipt storage",
            ))
        } else {
            None
        };
        if let Some(reason) = invalid {
            return Err(Box::new(RecordingBuildError {
                reason,
                application,
                backend,
            }));
        }
        let mut slots = Vec::new();
        if slots.try_reserve_exact(limits.rows.get()).is_err() {
            return Err(Box::new(RecordingBuildError {
                reason: RecordingError::Capacity("registry allocation"),
                application,
                backend,
            }));
        }
        if slots.capacity() != limits.rows.get() {
            return Err(Box::new(RecordingBuildError {
                reason: RecordingError::Capacity("unexpected granted registry capacity"),
                application,
                backend,
            }));
        }
        slots.resize_with(limits.rows.get(), || Slot {
            generation: 0,
            row: None,
            disposed: None,
        });
        backend.bind_runtime(&application.read());
        Ok(Self {
            application,
            backend,
            owner: Arc::new(()),
            limits,
            slots,
            last_generation: 0,
            charged: bytes.unwrap_or(0),
        })
    }
    pub fn read(&self) -> ApplicationRead {
        self.application.read()
    }
    pub fn history(&self) -> &[crate::authoring::operations::CommittedChange] {
        self.application.history()
    }
    pub fn edit(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<ApplicationOperationResult, RecordingError> {
        Ok(self.application.execute(expected, edit)?)
    }
    pub fn edit_with_origin(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
        origin: crate::authoring::operations::OperationOrigin,
    ) -> Result<ApplicationOperationResult, RecordingError> {
        Ok(self
            .application
            .execute_with_origin(expected, edit, origin)?)
    }
    pub fn charged_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(self.charged)
    }
    /// Perform a bounded off-thread preview projection of a sealed, complete, quiescent take
    /// (e.g., for pass selection and carry-out inspection).
    ///
    /// Calls `refresh` to verify current backend quality/quiescence (which may advance
    /// `QualityVersion` if backend quality changed) and `backend.project` bounded by
    /// `self.limits.projection_bytes`, without advancing attempt custody or modifying
    /// `row.projection`. Commit still re-verifies quality and projects under
    /// `prepare_commit` / `publish_commit`.
    pub fn project_for_preview(
        &mut self,
        capture: &CaptureCapability,
    ) -> Result<<B::Context as RecordingContext>::Projection, RecordingError> {
        let index = self.index(capture)?;
        self.refresh(index)?;
        if self.backend.has_active_capture() {
            return Err(RecordingError::ActiveCapture);
        }
        let row = self.row(index)?;
        if row.prepared.is_some() {
            return Err(RecordingError::Busy);
        }
        if row
            .result
            .as_ref()
            .is_some_and(|result| result.effect() != OperationEffect::None)
        {
            return Err(RecordingError::Intent("successful capture is terminal"));
        }
        if row.observation.state != CaptureState::Complete
            || row.observation.saturated
            || !row.observation.sources_quiescent
        {
            return Err(RecordingError::Unresolved);
        }
        let take = row.take;
        let projection = self.backend.project(take, self.limits)?;
        if B::Context::projection_retained_bytes(&projection)?.as_u64()
            > self.limits.projection_bytes.as_u64()
        {
            return Err(RecordingError::Capacity("preview projection storage"));
        }
        Ok(projection)
    }
}
/// Cold editors still need atomic admission and undo while a take is retained.
/// Only lend reservations, never the replaceable application owner itself.
impl<B: CaptureBackend> RecordingOwner<std::convert::Infallible, B> {
    pub fn reserve_edit(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<
        super::super::application::ApplicationReservation<'_, std::convert::Infallible>,
        super::super::operations::OperationAdmissionError,
    > {
        let prepared = self.application.prepare(expected, edit)?;
        Ok(self.application.reserve(prepared))
    }

    pub fn reserve_history(
        &mut self,
        expected: ExpectedRevision,
        direction: super::super::operations::HistoryDirection,
    ) -> Result<
        super::super::application::ApplicationReservation<'_, std::convert::Infallible>,
        super::super::operations::OperationAdmissionError,
    > {
        let prepared = self.application.prepare_history(expected, direction)?;
        Ok(self.application.reserve(prepared))
    }

    pub fn trim_history(
        &mut self,
        count: super::super::operations::HistoryUnitCount,
    ) -> Result<
        super::super::operations::HistoryTrimReport,
        super::super::operations::HistoryControlError,
    > {
        self.application.trim_history(count)
    }
}

mod commit;

mod runtime;

#[cfg(test)]
mod retention_tests;
