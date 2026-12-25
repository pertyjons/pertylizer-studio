//! Save sessions, requests, paths and recovery identity.
use super::*;

macro_rules! count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[must_use]
        pub struct $name(usize);
        impl $name {
            pub const fn new(value: usize) -> Self {
                Self(value)
            }
            pub const fn get(self) -> usize {
                self.0
            }
        }
    };
}
count!(SaveSessionCount);
count!(SaveQueueCount);
count!(RecoverySlotCount);

/// Identity reserved at session admission, before any recovery filesystem work.
/// It grants neither a line lock nor authority over an existing persistent head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RecoveryLineSeed(crate::format::PublicationId);
impl RecoveryLineSeed {
    pub fn generate() -> Result<Self, crate::format::PublicationError> {
        crate::format::PublicationId::generate().map(Self)
    }
}
impl std::fmt::Display for RecoveryLineSeed {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(output)
    }
}

/// An admitted absolute output path; alias checks never retarget this path.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct SavePath(PathBuf);
impl TryFrom<PathBuf> for SavePath {
    type Error = InvalidSavePath;
    fn try_from(path: PathBuf) -> Result<Self, Self::Error> {
        if !path.is_absolute() || path.file_name().is_none() {
            return Err(InvalidSavePath);
        }
        Ok(Self(path))
    }
}
impl SavePath {
    pub fn as_path(&self) -> &Path {
        &self.0
    }
    pub(in super::super) fn storage(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        bytes::<u8>(self.0.capacity())
    }
    pub(in super::super) fn try_clone(&self) -> Result<Self, TryReserveError> {
        let mut path = PathBuf::new();
        path.try_reserve_exact(self.0.as_os_str().len())?;
        path.push(&self.0);
        Ok(Self(path))
    }
}
#[derive(Debug, thiserror::Error)]
#[error("save destinations must be absolute paths naming a file")]
pub struct InvalidSavePath;

/// A path supplied by a trusted backend. SaveHost obtains it only through
/// backend methods, never through ordinary frontend path input.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct RecoverySlot(SavePath);
impl RecoverySlot {
    pub fn new(path: SavePath) -> Self {
        Self(path)
    }
    pub fn as_path(&self) -> &Path {
        self.0.as_path()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(in super::super) struct SessionOrdinal(pub(in super::super) u64);
/// Ordered only within the same SaveSessionId; it is not a host-wide clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct SaveSequence(pub(in super::super) u64);
impl SaveSequence {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    pub(in super::super) fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
    pub(in super::super) const ZERO: Self = Self(0);
}
#[derive(Debug, Clone)]
#[must_use]
pub struct SaveSessionId {
    pub(in super::super) root: Arc<()>,
    pub(in super::super) ordinal: SessionOrdinal,
}
impl PartialEq for SaveSessionId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.root, &other.root) && self.ordinal == other.ordinal
    }
}
impl Eq for SaveSessionId {}
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct SaveRequestId {
    pub(in super::super) session: SaveSessionId,
    pub(in super::super) sequence: SaveSequence,
}
impl SaveRequestId {
    pub fn session(&self) -> &SaveSessionId {
        &self.session
    }
    pub const fn sequence(&self) -> SaveSequence {
        self.sequence
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(in super::super) struct RecoveryIncarnation(pub(in super::super) u64);
#[derive(Debug, Clone)]
#[must_use]
pub struct RecoveryId {
    pub(in super::super) root: Arc<()>,
    pub(in super::super) incarnation: RecoveryIncarnation,
}
impl PartialEq for RecoveryId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.root, &other.root) && self.incarnation == other.incarnation
    }
}
impl Eq for RecoveryId {}
