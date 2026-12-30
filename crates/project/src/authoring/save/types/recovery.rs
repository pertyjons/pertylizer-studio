//! Recovery policy, offers, mutations and cleanup.
use super::*;
use crate::authoring::operations::ApplicationCore;

#[derive(Debug)]
#[must_use]
pub enum RecoveryDiscovery {
    Exhausted,
    Offer(RecoveryId),
    Inspection(RecoveryId),
}
#[derive(Debug)]
#[must_use]
pub enum RecoveryCleanup<E> {
    Removed(RecoveryId),
    Deferred(RecoveryId),
    Superseded(RecoveryId),
    Failed { id: RecoveryId, error: E },
}
/// Explicit release of in-process custody, not successful on-disk deletion.
/// The caller must surface that the retained capture may appear on a later scan.
#[derive(Debug)]
#[must_use]
pub struct RecoveryAbandonment {
    pub recovery: RecoveryId,
    /// A live session remains manually writable; autosave needs explicit retry.
    pub session: Option<SaveSessionId>,
}
/// A failed disk allocation may have left files at this reserved identity.
/// Releasing the reservation does not delete or adopt those files.
#[derive(Debug)]
#[must_use]
pub struct RecoveryAllocationAbandonment {
    pub session: SaveSessionId,
    pub seed: RecoveryLineSeed,
}

#[must_use]
pub struct SaveRecoveryOpen<E> {
    pub session: SaveSessionId,
    pub application: ApplicationCore,
    pub cleanup: Option<RecoveryCleanup<E>>,
}

/// Fixed recovery capability captured when a file host is constructed.
/// Disabled hosts never access recovery storage and reject autosave admission.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryPolicy {
    Disabled,
    #[default]
    Enabled,
}

/// A backend-issued line and its exact observed head. Neither may be derived
/// from a frontend's original project path. The backend owns durable assets and
/// lifetime exclusion inside these capabilities, outside the manual capture grant.
#[must_use]
pub struct BackendRecoveryOffer<L, H> {
    pub line: L,
    pub head: H,
    pub kind: RecoveryOfferKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryOfferKind {
    Ordinary,
    Inspection,
}

#[must_use]
pub enum RecoveryMutation<H, E> {
    Durable(H),
    /// The new head is durable, but obsolete-file cleanup remains incomplete.
    /// Keep this exact capability for retry; a fresh observation grants nothing.
    CleanupPending {
        head: H,
        error: E,
    },
    /// The capability binds every possible selected head of this attempted cut.
    /// A retry must validate that exact set and freshly publish before collection.
    Uncertain {
        head: H,
        error: E,
    },
}

#[must_use]
pub enum RecoveryConnection {
    Untitled,
    /// Granted only after acceptance-time original publication and destination
    /// policy checks. A recovery capture's own publication is never used here.
    Manual {
        path: SavePath,
        publication: crate::format::PublicationId,
    },
}
#[must_use]
pub enum RecoveryRead<E> {
    Ready {
        project: Box<LoadedProject>,
        connection: RecoveryConnection,
    },
    /// Move this capability out of the ordinary offer gate. Preserve the line
    /// for explicit inspection; do not infer discard or overwrite authority.
    Inspection(E),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryOpenMode {
    Reconnect,
    Unsaved,
}

pub type BackendRecoveryDiscovery<B> = Result<
    Option<
        BackendRecoveryOffer<<B as SaveBackend>::RecoveryLine, <B as SaveBackend>::RecoveryHead>,
    >,
    <B as SaveBackend>::Error,
>;
