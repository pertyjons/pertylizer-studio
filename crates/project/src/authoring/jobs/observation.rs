//! Observable job state, outcomes and publication facts.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Discarding,
    Publishing,
    Succeeded,
    Failed,
    Cancelled,
}
impl JobState {
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkUnit {
    Items,
    Frames,
    Bytes,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStage {
    Preparation,
    Rendering,
    Analysis,
    Conversion,
    Finalization,
    Publication,
    Cleanup,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobProgress {
    pub stage: JobStage,
    pub unit: WorkUnit,
    pub completed: WorkCount,
    pub total: Option<WorkCount>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    Requested,
    TooLate,
    AlreadyTerminal,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    KnownPresent,
    KnownAbsent,
    PresenceUnknown,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemporaryOutcome {
    Owned,
    NotCreated,
    Removed,
    CleanupFailed(String),
    CreationUnknown(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemporaryFact {
    pub path: PathBuf,
    pub outcome: TemporaryOutcome,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicationOutcome {
    Prepared,
    InFlight,
    Published,
    Failed(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicationDurability {
    InFlight,
    Synced,
    Failed(String),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct OutputDigest([u8; 32]);
impl OutputDigest {
    pub const fn from_sha256(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicationFact {
    pub path: PathBuf,
    pub outcome: PublicationOutcome,
    pub prepared_digest: Option<OutputDigest>,
    pub prepared_bytes: Option<JobBytes>,
    pub durability: Option<PublicationDurability>,
}
impl PublicationFact {
    pub fn has_unknown_outcome(&self) -> bool {
        self.outcome == PublicationOutcome::InFlight
            || self.durability == Some(PublicationDurability::InFlight)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct CustodyOwner(String);
impl CustodyOwner {
    pub fn try_new(value: String) -> Result<Self, JobError> {
        if value.is_empty() || value.len() > 512 {
            Err(JobError::Limit("custody owner label"))
        } else {
            Ok(Self(value))
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustodyDisposition {
    Removed,
    Transferred {
        owner: CustodyOwner,
        presence: Presence,
        acknowledged_outcome: TemporaryOutcome,
    },
    Abandoned {
        presence: Presence,
        acknowledged_outcome: TemporaryOutcome,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub temporary: PathBuf,
    pub disposition: CustodyDisposition,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ResultToken {
    pub(super) job: JobId,
    pub(super) resolution: ResolutionOrdinal,
}
impl ResultToken {
    pub const fn job(self) -> JobId {
        self.job
    }
    pub const fn resolution(self) -> ResolutionOrdinal {
        self.resolution
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobDiagnosticCode {
    WorkerFailure,
    WorkerPanic,
    SpawnFailure,
    ResourceLimit,
    Io,
    OwnershipFailure,
    IncompletePublication,
    Cancellation,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobDiagnostic {
    pub code: JobDiagnosticCode,
    pub stage: Option<JobStage>,
    pub message: String,
}
#[derive(Debug, Clone)]
pub struct JobObservation {
    pub id: JobId,
    pub input: InputIdentity,
    pub state: JobState,
    pub cancel_requested: bool,
    pub progress: Option<JobProgress>,
    pub diagnostics: Vec<JobDiagnostic>,
    pub temporaries: Vec<TemporaryFact>,
    pub publications: Vec<PublicationFact>,
    pub resolutions: Vec<Resolution>,
    pub token: Option<ResultToken>,
    pub joined: bool,
    pub publication_unknown_acknowledged: bool,
}
pub struct CapturedJob<L, O> {
    pub input: Arc<JobCapture<L>>,
    pub options: Arc<O>,
}
pub struct RetainedResult<R> {
    pub observation: JobObservation,
    pub payload: Option<Arc<R>>,
}
pub enum CloseResult {
    Ready,
    NotReady(Vec<JobObservation>),
}
#[derive(Debug, Error)]
pub enum JobError {
    #[error("job service resource limit: {0}")]
    Limit(&'static str),
    #[error("job belongs to another registry or has never been admitted")]
    Foreign,
    #[error("job has already been released")]
    AlreadyReleased,
    #[error("job capture precondition is stale or foreign")]
    Revision,
    #[error("job service is closing")]
    Closing,
    #[error("job record lock is poisoned")]
    Poisoned,
    #[error("job operation is invalid in its current state")]
    State,
    #[error("job cancellation requested")]
    Cancelled,
    #[error("job result/custody is not resolved or worker is not joined")]
    NotReady,
    #[error("job result acknowledgement is stale")]
    StaleAcknowledgement,
    #[error("job I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("supervised job worker panicked")]
    WorkerPanic,
    #[error("job preparation: {0}")]
    Preparation(String),
    /// A Note Grid module refuses the captured notes. The text is for a person,
    /// so it names the module's card instead of its internal identity.
    #[error("{module}: {reason}")]
    NoteModule { module: String, reason: String },
    #[error("job {stage:?}: {message}")]
    Execution { stage: JobStage, message: String },
}
