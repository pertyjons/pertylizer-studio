//! Save refusals and failed publications.
use super::*;

#[derive(Debug, thiserror::Error)]
pub enum SaveError<E: std::error::Error + 'static> {
    #[error("cannot reserve recovery line identity: {0}")]
    RecoveryIdentity(#[from] crate::format::PublicationError),
    #[error("portable project export is unavailable for this file host")]
    PortableUnavailable,
    #[error("portable project preparation: {0}")]
    Portable(#[source] Box<crate::sampling::PortableProjectError>),
    #[error("save backend failed: {0}")]
    Backend(E),
    #[error("project replaced at {destination:?}, but durability failed: {source}")]
    ReplacedWithoutDurability {
        destination: SavePath,
        #[source]
        source: E,
    },
    #[error(transparent)]
    Capture(#[from] CaptureError),
    #[error(transparent)]
    History(#[from] HistoryControlError),
    #[error(transparent)]
    Storage(#[from] SnapshotStorageError),
    #[error(transparent)]
    Allocation(#[from] TryReserveError),
    #[error(transparent)]
    Open(#[from] crate::authoring::revision::RevisionError),
    #[error(transparent)]
    Application(#[from] crate::authoring::operations::OperationAdmissionError),
    #[error("save host retained storage or registry capacity is exhausted")]
    Capacity,
    #[error("native recovery is unavailable for this file host")]
    RecoveryUnavailable,
    #[error("the session has no failed, unclaimed recovery allocation to abandon")]
    NoFailedRecoveryAllocation,
    #[error("save identity counter is exhausted")]
    CounterExhausted,
    #[error("a live session must confirm this file's replacement before it can be opened")]
    UnconfirmedDestination,
    #[error("save capability belongs to a different host")]
    ForeignHost,
    #[error("save session has expired")]
    ExpiredSession,
    #[error("Application belongs to a different open lifetime")]
    ForeignApplication,
    #[error("Application lifetime is already registered")]
    AlreadyRegistered,
    #[error("the destination is owned by another live document")]
    DestinationOwned,
    #[error("Export Copy cannot replace any active project destination")]
    ActiveExportDestination,
    #[error("the document has no active save destination")]
    MissingDestination,
    #[error("queued writes must finish or be explicitly cancelled before closing")]
    PendingWrites,
    #[error("clean close requires the actual saved history state")]
    UnsavedChanges,
    #[error("only one live untitled recovery session is admitted")]
    UntitledSessionOwned,
    #[error("the recovery slot belongs to another live document")]
    RecoverySlotOwned,
    #[error("project files and recovery slots must use separate destinations")]
    RecoveryDestination,
    #[error("the recovery cache supplied two paths for one physical slot")]
    RecoveryAlias,
    #[error("an unanswered previous-session recovery offer blocks this write")]
    RecoveryOfferPending,
    #[error("recovery capture requires explicit inspection: {source}")]
    RecoveryInspection {
        id: RecoveryId,
        #[source]
        source: E,
    },
    #[error("recovery head replacement has uncertain durability: {source}")]
    RecoveryUncertain {
        #[source]
        source: E,
        superseded: Option<RecoveryId>,
    },
    #[error("recovery head is durable but cleanup remains incomplete: {source}")]
    RecoveryCleanupPending {
        #[source]
        source: E,
        superseded: Option<RecoveryId>,
    },
    #[error("recovery incarnation is absent or superseded")]
    ExpiredRecovery,
    #[error("loaded Core must start at a fresh open revision without undo history")]
    NotFreshLoad,
    #[error("replacement requires completed runtime retirement")]
    RuntimeStillActive,
    #[error("canonical state changed after replacement preflight")]
    ReplacementChanged,
}
#[derive(Debug, thiserror::Error)]
#[error("save request failed: {cause}")]
pub struct SaveFailure<E: std::error::Error + 'static> {
    pub request: Option<SaveRequestId>,
    pub cause: SaveError<E>,
}
