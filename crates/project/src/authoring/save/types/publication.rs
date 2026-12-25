//! Save intents, observations, outcomes and closures.
use super::*;

#[derive(Debug)]
#[must_use]
pub enum SaveIntent {
    Save,
    SaveAs(SavePath),
    ExportCopy(SavePath),
    ExportPortable(SavePath, crate::sampling::SourceProvenancePolicy),
    Autosave,
}
impl SaveIntent {
    pub(in super::super) fn storage(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Self::SaveAs(p) | Self::ExportCopy(p) | Self::ExportPortable(p, _) => p.storage(),
            Self::Save | Self::Autosave => Ok(SnapshotStorageBytes::NONE),
        }
    }
}
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct SaveLimits {
    pub sessions: SaveSessionCount,
    pub queued_per_session: SaveQueueCount,
    /// Session-owned lines and pending cleanup; inspection cannot consume these slots.
    pub recovery_slots: RecoverySlotCount,
    pub recovery_inspections: RecoverySlotCount,
    /// Retained host registry, path and capture backing; no sharing credit.
    pub storage: SnapshotStorageBytes,
    pub capture_storage: SnapshotStorageBytes,
    /// Returned receipts have their own grant; callers bound concurrently held receipts.
    pub receipt_storage: SnapshotStorageBytes,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirtyState {
    Unsaved,
    Clean,
    Dirty,
}
/// Whether the historical marker still describes the active file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedMarkerValidity {
    NoMarker,
    Current,
    /// The active destination was replaced without confirmed durability.
    /// Undo cannot make this historical marker authoritative again.
    Invalidated,
}
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct SaveObservation {
    pub observed_revision: ProjectRevision,
    pub observed_state: HistoryStateId,
    pub saved_revision: Option<ProjectRevision>,
    pub saved_state: Option<HistoryStateId>,
    pub saved_marker_validity: SavedMarkerValidity,
    /// Current manual-file witness, absent for unversioned development backends.
    pub saved_publication: Option<crate::format::PublicationId>,
    /// Last confirmed manual publication observed by this session. Retained after
    /// uncertain replacement solely to classify recovery; it grants no clean marker.
    pub recovery_base_publication: Option<crate::format::PublicationId>,
    pub dirty: DirtyState,
    pub recovery_blocked_by_offer: bool,
    /// Automatic line allocation stopped after a reported failure; explicit retry is required.
    pub recovery_allocation_failed: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDisposition {
    Clean,
    Discard,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavePublicationKind {
    Manual,
    ExportCopy,
    Portable(crate::sampling::SourceProvenancePolicy),
    Autosave,
}
/// The manual publication known at the exact requested name. A distinct name
/// carries no authority to replace another writer's publication.
#[derive(Clone, Copy, Debug)]
pub enum DestinationWitness {
    Other,
    Active(Option<crate::format::PublicationId>),
}

/// The filesystem cut and its durability are separate observable facts.
#[derive(Debug)]
#[must_use]
pub enum ProjectWriteOutcome<E> {
    /// The backend's required replacement and durability steps completed.
    /// Concrete codec/platform qualification remains the backend's obligation.
    Durable {
        publication: Option<crate::format::PublicationId>,
    },
    /// Replacement completed. The destination contains the captured bytes,
    /// but a later durability step failed; the saved marker must not advance.
    ReplacedWithoutDurability {
        publication: Option<crate::format::PublicationId>,
        source: E,
    },
}
#[derive(Debug)]
#[must_use]
pub struct SavePublication<E> {
    pub request: SaveRequestId,
    pub revision: ProjectRevision,
    pub history_state: HistoryStateId,
    pub kind: SavePublicationKind,
    pub redactions: Vec<crate::sampling::ProvenanceRedaction>,
    pub destination: Option<SavePath>,
    /// Manual/export witness; autosave never grants manual-file authority.
    pub publication: Option<crate::format::PublicationId>,
    pub cleanup: Vec<RecoveryCleanup<E>>,
}
#[derive(Debug)]
#[must_use]
pub struct SaveSessionClosure<E: std::error::Error + 'static> {
    pub session: SaveSessionId,
    pub cleanup: Vec<RecoveryCleanup<E>>,
    /// Failed allocation may have left a directory without a claimed head.
    /// Close releases that reservation explicitly through this receipt.
    pub abandoned_allocation: Option<RecoveryAllocationAbandonment>,
    /// Failure to discover/inherit old untracked cleanup never reverses close.
    pub warning: Option<SaveError<E>>,
}
#[must_use]
pub struct SaveReplacement<P, E: std::error::Error + 'static> {
    pub session: SaveSessionId,
    pub application: crate::authoring::application::ApplicationService<P>,
    pub closed: SaveSessionClosure<E>,
}

#[must_use]
pub enum ColdOpenIntent {
    Native(SavePath),
    Recovery(RecoveryId, RecoveryOpenMode),
}

/// Validated document and retained assets decoded under file authority. This
/// contains no application, open-instance token, history or runtime ownership.
#[derive(Debug)]
#[must_use]
pub struct LoadedProject(
    pub(in super::super) crate::authoring::revision::InitialDocument,
    Option<crate::format::PublicationId>,
);
impl LoadedProject {
    /// Metadata supplied by the trusted decoder, outside authored state.
    #[must_use = "the returned value carries the publication metadata"]
    pub fn with_publication(mut self, publication: crate::format::PublicationId) -> Self {
        self.1 = Some(publication);
        self
    }
    pub const fn publication(&self) -> Option<crate::format::PublicationId> {
        self.1
    }

    pub fn document(&self) -> &crate::document::ProjectDocument {
        self.0.document()
    }
    pub fn assets(&self) -> &crate::assets::CanonicalAssets {
        self.0.assets()
    }
    pub fn new(
        candidate: crate::document::ProjectCandidate,
        assets: crate::assets::CanonicalAssets,
    ) -> Result<Self, crate::authoring::revision::RevisionError> {
        crate::authoring::revision::InitialDocument::prepare(candidate, assets)
            .map(|document| Self(document, None))
    }
}
