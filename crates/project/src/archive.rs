//! Bounded native project archive codec and legacy format dispatch.
//! Encoding writes to the supplied stream; atomic file replacement belongs to the caller.

mod codec;
#[cfg(test)]
mod tests;

pub use codec::{DecodedArchive, decode, encode, read_publication};

use crate::format::{AssetReadError, ByteLength, FormatError, FormatReadError, FormatReadLimits};
use std::io;

#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct ArchiveLimits {
    format: FormatReadLimits,
    input_bytes: ByteLength,
}
impl ArchiveLimits {
    /// Trusted resource limits for the decoded format and the physical input.
    pub const fn new(format: FormatReadLimits, input_bytes: ByteLength) -> Self {
        Self {
            format,
            input_bytes,
        }
    }

    pub const DEFAULT: Self = Self {
        format: FormatReadLimits::DEFAULT,
        input_bytes: ByteLength::new(40 * 1024 * 1024 * 1024),
    };
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("invalid native archive structure: {0}")]
    Structure(&'static str),
    #[error("archive input exceeds its trusted byte limit")]
    InputLimit,
    #[error("archive entry count exceeds its trusted limit")]
    EntryLimit,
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
    Read(#[from] FormatReadError),
    #[error(transparent)]
    Asset(#[from] AssetReadError),
    #[error(transparent)]
    AssetData(#[from] crate::assets::AssetError),
}

impl From<zip::result::ZipError> for ArchiveError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(Box::new(error))
    }
}
