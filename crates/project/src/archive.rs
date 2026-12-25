//! Bounded native project archive codec and legacy format dispatch.
//! Encoding writes to the supplied stream; atomic file replacement belongs to the caller.

mod codec;
mod directory;
mod inventory;
pub use inventory::{ArchiveMemberCount, SourceArchiveMember, SourceArchiveMembers};
mod member;
#[cfg(test)]
mod tests;

pub use codec::{
    DecodedArchive, decode, decode_package, encode, encode_package, inspect_project_kind,
};

use crate::format::{AssetReadError, ByteLength, FormatError, FormatReadError, FormatReadLimits};
use std::io;

#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct ArchiveLimits {
    format: FormatReadLimits,
    metadata_bytes: ByteLength,
    input_bytes: ByteLength,
}
impl ArchiveLimits {
    /// Trusted resource limits for the decoded format, ZIP metadata and physical input.
    pub const fn new(
        format: FormatReadLimits,
        metadata_bytes: ByteLength,
        input_bytes: ByteLength,
    ) -> Self {
        Self {
            format,
            metadata_bytes,
            input_bytes,
        }
    }

    pub const DEFAULT: Self = Self {
        format: FormatReadLimits::DEFAULT,
        metadata_bytes: ByteLength::new(64 * 1024 * 1024),
        input_bytes: ByteLength::new(40 * 1024 * 1024 * 1024),
    };
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("invalid native archive structure: {0}")]
    Structure(&'static str),
    #[error("archive directory exceeds its trusted metadata limit")]
    MetadataLimit,
    #[error("archive input exceeds its trusted byte limit")]
    InputLimit,
    #[error("archive entry count exceeds its trusted limit")]
    EntryLimit,
    #[error("archive size arithmetic overflow")]
    Overflow,
    #[error("archive contains an unsupported member {0:?}")]
    Member(String),
    #[error("archive member is missing: {0}")]
    Missing(String),
    #[error("archive I/O: {0}")]
    Io(#[from] io::Error),
    #[error("archive codec: {0}")]
    Zip(#[source] Box<zip::result::ZipError>),
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error(transparent)]
    Package(#[from] crate::format::package::PackageFormatError),
    #[error(transparent)]
    Read(#[from] FormatReadError),
    #[error(transparent)]
    Asset(#[from] AssetReadError),
    #[error(transparent)]
    AssetData(#[from] crate::assets::AssetError),
    #[error("archive allocation: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
}

impl From<zip::result::ZipError> for ArchiveError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(Box::new(error))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
struct ZipOffset(u64);
impl ZipOffset {
    const fn new(value: u64) -> Self {
        Self(value)
    }
    const fn get(self) -> u64 {
        self.0
    }
    fn add(self, bytes: ByteLength) -> Result<Self, ArchiveError> {
        self.0
            .checked_add(bytes.get())
            .map(Self)
            .ok_or(ArchiveError::Overflow)
    }
}
