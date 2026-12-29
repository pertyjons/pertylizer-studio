//! The dialect and a validated cursor position.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    ModMatrix,
    Control,
    AudioMono,
    AudioStereo,
    Note,
    NoteWithParams,
}

impl Dialect {
    pub(super) fn is_note(self) -> bool {
        matches!(self, Self::Note | Self::NoteWithParams)
    }

    pub(super) fn has_params(self) -> bool {
        matches!(self, Self::Control | Self::NoteWithParams) || self.is_audio()
    }

    pub(super) fn is_audio(self) -> bool {
        matches!(self, Self::AudioMono | Self::AudioStereo)
    }
}

/// A UTF-8 byte position tied to the buffer it was checked against.
#[must_use]
#[derive(Debug, Clone, Copy)]
pub struct Cursor<'a> {
    pub(super) source: &'a str,
    pub(super) position: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CursorError {
    #[error("source exceeds the YAMS byte limit")]
    SourceTooLong,
    #[error("cursor is outside the source")]
    OutOfBounds,
    #[error("cursor splits a UTF-8 character")]
    InvalidBoundary,
}

impl<'a> Cursor<'a> {
    /// Check the source size and byte boundary before any tokenization.
    pub fn new(source: &'a str, offset: usize) -> Result<Self, CursorError> {
        if source.len() > MAX_SOURCE_LEN {
            return Err(CursorError::SourceTooLong);
        }
        if offset > source.len() {
            return Err(CursorError::OutOfBounds);
        }
        if !source.is_char_boundary(offset) {
            return Err(CursorError::InvalidBoundary);
        }
        Ok(Self {
            source,
            position: u32::try_from(offset).map_err(|_| CursorError::OutOfBounds)?,
        })
    }
}
