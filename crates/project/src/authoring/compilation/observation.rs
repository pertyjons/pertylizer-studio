//! Runtime failures, observations and coordinator errors.
use super::*;

/// A managed host's previously confirmed work may already have been superseded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeUnavailabilityDisposition {
    Observed,
    IgnoredStale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeDiagnosticCode {
    CompilationFailed,
    AdmissionRefused,
    PublicationFailed,
    ResourceLimit,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeDiagnostic {
    pub code: RuntimeDiagnosticCode,
    pub message: String,
}

/// Checked complete diagnostic payload, prepared before consuming a work token.
#[derive(Debug)]
#[must_use]
pub struct RuntimeDiagnostics {
    pub(super) rows: Vec<RuntimeDiagnostic>,
    // Cold destruction order: text/rows precede their byte entitlement.
    pub(super) reservation: Option<super::super::recording::RuntimeDiagnosticReservation>,
}
impl PartialEq for RuntimeDiagnostics {
    fn eq(&self, other: &Self) -> bool {
        // Equality compares diagnostic content, not its accounting provenance.
        self.rows == other.rows
    }
}
impl Eq for RuntimeDiagnostics {}
impl RuntimeDiagnostics {
    /// Ordinary caller-owned diagnostics, outside native runtime accounting.
    pub fn new(diagnostics: Vec<RuntimeDiagnostic>) -> Result<Self, CoordinatorError> {
        validate_diagnostics(&diagnostics)?;
        Ok(Self {
            rows: diagnostics,
            reservation: None,
        })
    }
    pub fn as_slice(&self) -> &[RuntimeDiagnostic] {
        &self.rows
    }
    /// Original host-owned diagnostic credit, retained by shared failure views.
    /// Independently copied strings/rows are caller-owned and carry no authority.
    pub fn charged_bytes(&self) -> Option<super::super::recording::RuntimeBytes> {
        self.reservation
            .as_ref()
            .map(super::super::recording::RuntimeDiagnosticReservation::charged_bytes)
    }
}

/// One separately observed runtime refusal; it never changes authored content.
#[derive(Debug)]
#[must_use]
pub struct RuntimeFailure {
    pub(super) session: RuntimeSessionId,
    pub(super) revision: ProjectRevision,
    pub(super) diagnostics: RuntimeDiagnostics,
}

/// Allocation-free control refusal, separate from delivered compiler/host text.
/// The named session/revision remain readable after the scheduling caller drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RuntimeSchedulingFailure {
    session: RuntimeSessionId,
    revision: ProjectRevision,
    error: CoordinatorError,
}
impl RuntimeSchedulingFailure {
    pub const fn session(self) -> RuntimeSessionId {
        self.session
    }
    pub const fn revision(self) -> ProjectRevision {
        self.revision
    }
    pub const fn error(self) -> CoordinatorError {
        self.error
    }
}
impl RuntimeFailure {
    pub const fn session(&self) -> RuntimeSessionId {
        self.session
    }
    pub const fn revision(&self) -> ProjectRevision {
        self.revision
    }
    pub fn diagnostics(&self) -> &[RuntimeDiagnostic] {
        self.diagnostics.as_slice()
    }
}

/// Immutable telemetry capture; last refusal explicitly names its own revision.
#[derive(Debug, Clone)]
#[must_use]
pub struct RuntimeObservation {
    pub(super) owner: RuntimeOwnerIdentity,
    pub(super) session: RuntimeSessionId,
    pub(super) ended: bool,
    pub(super) editing: ProjectRevision,
    pub(super) queued: Option<ProjectRevision>,
    pub(super) compiling: Option<ProjectRevision>,
    pub(super) prepared: Option<ProjectRevision>,
    pub(super) installing: Option<ProjectRevision>,
    pub(super) audible: Option<ProjectRevision>,
    pub(super) audible_sequence: Option<CompilationSequence>,
    pub(super) scheduling_deferred: bool,
    pub(super) scheduling_failure: Option<RevisionOrdinal>,
    pub(super) last_failure: Option<Arc<RuntimeFailure>>,
}
impl RuntimeObservation {
    pub(in crate::authoring) fn has_runtime_claims(&self) -> bool {
        self.compiling.is_some()
            || self.prepared.is_some()
            || self.installing.is_some()
            || self.audible.is_some()
    }
    pub const fn owner_identity(&self) -> &RuntimeOwnerIdentity {
        &self.owner
    }
    /// Host-confirmed work, never queued/prepared/installing work. This is not
    /// proof of rendering or a PCM source. Combine with owner identity and
    /// session; revision alone can be recompiled.
    pub const fn audible_sequence(&self) -> Option<CompilationSequence> {
        self.audible_sequence
    }
    pub const fn scheduling_deferred(&self) -> bool {
        self.scheduling_deferred
    }
    /// Last control-side scheduling failure, cleared by successful enqueue or a
    /// new session. Compiler/host refusals retain their separately charged text.
    pub const fn scheduling_failure(&self) -> Option<RuntimeSchedulingFailure> {
        match self.scheduling_failure {
            Some(ordinal) => Some(RuntimeSchedulingFailure {
                session: self.session,
                revision: self.editing.with_ordinal(ordinal),
                error: CoordinatorError::CounterExhausted,
            }),
            None => None,
        }
    }
    pub const fn session(&self) -> RuntimeSessionId {
        self.session
    }
    pub const fn is_ended(&self) -> bool {
        self.ended
    }
    pub const fn editing(&self) -> ProjectRevision {
        self.editing
    }
    pub const fn queued(&self) -> Option<ProjectRevision> {
        self.queued
    }
    pub const fn compiling(&self) -> Option<ProjectRevision> {
        self.compiling
    }
    pub const fn prepared(&self) -> Option<ProjectRevision> {
        self.prepared
    }
    pub const fn installing(&self) -> Option<ProjectRevision> {
        self.installing
    }
    pub const fn audible(&self) -> Option<ProjectRevision> {
        self.audible
    }
    pub fn last_failure(&self) -> Option<&RuntimeFailure> {
        self.last_failure.as_deref()
    }
}

#[derive(Debug, Clone, Copy, Error, PartialEq, Eq)]
pub enum CoordinatorError {
    #[error("snapshot belongs to another canonical open lifetime")]
    ForeignLifetime,
    #[error("snapshot predates the current editing revision")]
    StaleSnapshot,
    #[error("the runtime session has ended")]
    SessionEnded,
    #[error("the current runtime session has not ended")]
    SessionStillActive,
    #[error("the checked runtime session or compilation counter is exhausted")]
    CounterExhausted,
    #[error("another compilation is in flight")]
    CompilationInFlight,
    #[error("another activation is waiting for host acknowledgement")]
    ActivationInFlight,
    #[error("ticket does not belong to the current coordinator/session/work item")]
    ForeignTicket,
    #[error("a runtime refusal must retain at least one nonempty diagnostic")]
    EmptyDiagnostic,
}
pub(super) fn validate_diagnostics(
    diagnostics: &[RuntimeDiagnostic],
) -> Result<(), CoordinatorError> {
    if diagnostics.is_empty()
        || diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.trim().is_empty())
    {
        Err(CoordinatorError::EmptyDiagnostic)
    } else {
        Ok(())
    }
}
