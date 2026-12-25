//! Failures from the cold native archive adapter.
use super::*;

#[derive(Debug, thiserror::Error)]
pub enum NativeFileError {
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[error(transparent)]
    Recovery(#[from] RecoveryError),
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[error("unable to validate selected recovery capture: {0}")]
    InvalidRecovery(#[source] std::sync::Arc<RecoveryError>),
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[error("recovery capture needs detached inspection: {0}")]
    DetachedRecovery(#[source] Box<crate::io::native_recovery::Detachment>),
    #[error("recovery head durability has not been confirmed")]
    UnconfirmedRecovery,
    #[error(transparent)]
    RecoveryRoot(#[from] RecoveryRootError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Publication(#[from] PublicationError),
    #[error(transparent)]
    Archive(#[from] archive::ArchiveError),
    #[error(transparent)]
    Atomic(#[from] atomic::AtomicWriteError),
    #[error(transparent)]
    Durability(#[from] atomic::DirectorySyncError),
    #[error(transparent)]
    Path(#[from] InvalidSavePath),
    #[error(transparent)]
    Document(#[from] perty_project::authoring::revision::RevisionError),
    #[error("project input must be a regular file: {0}")]
    NonRegular(PathBuf),
    #[error("the destination no longer contains the expected native publication")]
    ChangedPublication,
    #[error("legacy project requires explicit conversion before native admission")]
    ImportRequired,
    #[error("native recovery is not enabled")]
    RecoveryUnavailable,
    #[error("cannot establish whether file paths identify distinct destinations")]
    AliasIdentityUnavailable,
}
