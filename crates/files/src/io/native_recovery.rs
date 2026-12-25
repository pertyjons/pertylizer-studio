//! Native recovery storage. All operations are cold and use nonblocking locks.
//! The cache is private to cooperating processes; external namespace mutation
//! during an operation is outside its exclusion contract.
mod adapter;
mod collection;
mod discovery;
mod files;
mod heads;
mod original;
mod types;
mod uncertainty;
use super::atomic::{self, DurableWriteOutcome};
use super::native_recovery_root::{NativeRecoveryRoot, RecoveryRootError};
pub(crate) use adapter::{ClaimedLine, HeadCapability, RecoveryAccess};
pub(crate) use discovery::RecoveryLines;
pub(super) use files::NONBLOCK_NOFOLLOW;
use files::*;
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    assets::CanonicalAssets,
    authoring::save::RecoveryLineSeed,
    document::ProjectDocument,
    format::{PublicationError, PublicationId},
};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use types::*;
pub(crate) use types::{Association, Eligibility, ObservedHead, RecoveryLineId};
pub use types::{Detachment, UncertainHead};

#[derive(Debug, thiserror::Error)]
pub enum RecoveryError {
    #[error(transparent)]
    Root(#[from] RecoveryRootError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Entropy(#[from] PublicationError),
    #[error(transparent)]
    Archive(#[from] archive::ArchiveError),
    #[error(transparent)]
    Atomic(#[from] atomic::AtomicWriteError),
    #[error(transparent)]
    Durability(#[from] atomic::DirectorySyncError),
    #[error("recovery head replacement has uncertain durability: {source}")]
    UncertainHead {
        uncertainty: Box<UncertainHead>,
        #[source]
        source: atomic::DirectorySyncError,
    },
    #[error("recovery coordination is held by another operation or live session")]
    Busy,
    #[error("recovery capability belongs to a replaced cache, line or head")]
    StaleCapability,
    #[error("recovery path is not a regular file or private directory: {0}")]
    NonRegular(PathBuf),
    #[error("recovery metadata exceeds its admitted size")]
    MetadataLimit,
    #[error("unsupported recovery head format or version")]
    UnsupportedHead,
    #[error("recovery association must name an absolute file path")]
    InvalidAssociation,
    #[error("a live recovery head must have a positive order")]
    InvalidHeadOrder,
    #[error("recovery head order is exhausted")]
    OrderExhausted,
    #[error("recovery archive bytes or capture identity differ from the selected head")]
    Integrity,
    #[error("recovery line has no selected live capture")]
    NoCapture,
}

/// Collection failures preserve whether a replacement head is already durable.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CollectionFailure {
    #[error(transparent)]
    Unconfirmed(#[from] RecoveryError),
    #[error("recovery head is durable but obsolete archive cleanup failed: {source}")]
    Cleanup {
        confirmed: Box<ObservedHead>,
        #[source]
        source: RecoveryError,
    },
}

/// One independent lifetime lock. Dropping it releases the kernel claim.
/// The coordination file is never unlinked by this implementation.
pub(crate) struct LineClaim {
    cache: CacheGeneration,
    line: RecoveryLineId,
    lock: KernelClaim,
}
impl LineClaim {
    #[cfg(test)]
    pub(crate) fn id(&self) -> RecoveryLineId {
        self.line
    }
}
struct CaptureWrite<'a> {
    order: HeadOrder,
    document: &'a ProjectDocument,
    assets: &'a CanonicalAssets,
    association: Association,
}
pub(crate) struct RecoveryStore {
    root: PathBuf,
    generation: CacheGeneration,
    coordination: File,
    limits: ArchiveLimits,
    #[cfg(test)]
    sync_directory: fn(RecoveryWrite, &File) -> io::Result<()>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryWrite {
    Archive,
    Head,
}

impl RecoveryStore {
    /// The caller supplies an existing private cache directory. A missing or
    /// malformed generation is not repaired or overwritten by an opener.
    pub(crate) fn open(root: PathBuf, limits: ArchiveLimits) -> Result<Self, RecoveryError> {
        if !cfg!(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "native recovery filesystem adapter is not qualified on this platform",
            )
            .into());
        }
        directory(&root)?;
        let mut initialization = initialize_coordination(&root)?;
        let coordination = &mut initialization.0;
        let generation =
            read_json::<CacheMetadata>(coordination, "pertylizer-recovery-cache")?.validate()?;
        // Keep an unlocked identity anchor. The operation lock is acquired on a
        // separate open description, so its drop cannot unlock another operation.
        let coordination = coordination.try_clone()?;
        drop(initialization);
        Ok(Self {
            root,
            generation,
            coordination,
            limits,
            #[cfg(test)]
            sync_directory: |_, file| file.sync_all(),
        })
    }
    fn operation(&self) -> Result<KernelClaim, RecoveryError> {
        directory(&self.root)?;
        let file = regular(&self.root.join("coordination.lock"))?;
        let mut claim = lock(file)?;
        let file = &mut claim.0;
        if !same_file(file, &self.coordination)?
            || read_json::<CacheMetadata>(file, "pertylizer-recovery-cache")?.validate()?
                != self.generation
        {
            return Err(RecoveryError::StaleCapability);
        }
        Ok(claim)
    }
    fn line_path(&self, line: RecoveryLineId) -> PathBuf {
        self.root.join(line.filename())
    }
    fn validate_claim(&self, claim: &LineClaim) -> Result<PathBuf, RecoveryError> {
        if claim.cache != self.generation {
            return Err(RecoveryError::StaleCapability);
        }
        let path = self.line_path(claim.line);
        directory(&path)?;
        let current = regular(&path.join("line.lock"))?;
        if !same_file(&claim.lock.0, &current)? {
            return Err(RecoveryError::StaleCapability);
        }
        Ok(path)
    }
    pub(crate) fn new_line(&self, seed: RecoveryLineSeed) -> Result<LineClaim, RecoveryError> {
        let _operation = self.operation()?;
        let line = RecoveryLineId::parse(&seed.to_string())?;
        let path = self.line_path(line);
        create_directory(&path)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path.join("line.lock"))?;
        let file = lock(file)?;
        file.0.sync_all()?;
        File::open(&path)?.sync_all()?;
        File::open(&self.root)?.sync_all()?;
        let claim = LineClaim {
            cache: self.generation,
            line,
            lock: file,
        };
        let initial = Head {
            format: "pertylizer-recovery-head".into(),
            version: 1,
            cache: self.generation,
            line,
            order: HeadOrder::INITIAL,
            body: HeadState::Retired {},
        };
        self.write_head(&path, None, &initial)?;
        Ok(claim)
    }
}
#[cfg(test)]
mod tests;
