//! What a take is recorded for, and the identities of its notes.
use crate::authoring::{operations::NoteCommitWindow, revision::ProjectSnapshot};
use crate::{
    automation::SongTick,
    identity::PatternId,
    notes::{ClipTick, TickSpan},
};
use thiserror::Error;

/// How many note segments a take may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct RecordedNoteCount(usize);
impl RecordedNoteCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

/// One key source of a take. It names nothing in the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordedSourceGeneration(std::num::NonZeroU64);
impl RecordedSourceGeneration {
    pub fn try_new(value: u64) -> Result<Self, RecordingError> {
        std::num::NonZeroU64::new(value)
            .map(Self)
            .ok_or(RecordingError::Intent(
                "recorded source generation must be nonzero",
            ))
    }
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordedOccurrenceOrdinal(std::num::NonZeroU64);
impl RecordedOccurrenceOrdinal {
    pub fn try_new(value: u64) -> Result<Self, RecordingError> {
        std::num::NonZeroU64::new(value)
            .map(Self)
            .ok_or(RecordingError::Intent(
                "recorded occurrence ordinal must be nonzero",
            ))
    }
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordedOccurrence {
    source: RecordedSourceGeneration,
    ordinal: RecordedOccurrenceOrdinal,
}
impl RecordedOccurrence {
    pub const fn new(source: RecordedSourceGeneration, ordinal: RecordedOccurrenceOrdinal) -> Self {
        Self { source, ordinal }
    }
    pub const fn source(self) -> RecordedSourceGeneration {
        self.source
    }
    pub const fn ordinal(self) -> RecordedOccurrenceOrdinal {
        self.ordinal
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourceInterval {
    start: SongTick,
    end: SongTick,
}
impl SourceInterval {
    pub fn new(start: SongTick, end: SongTick) -> Result<Self, RecordingError> {
        if start >= end {
            return Err(RecordingError::Intent("source interval must be nonempty"));
        }
        Ok(Self { start, end })
    }
    pub const fn start(self) -> SongTick {
        self.start
    }
    pub const fn end(self) -> SongTick {
        self.end
    }
    pub const fn length(self) -> TickSpan {
        TickSpan::new(self.end.as_u64() - self.start.as_u64())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingQuantization {
    Off,
    Grid(TickSpan),
}
#[derive(Debug, Error)]
pub enum RecordingError {
    #[error("recorded occurrence {occurrence:?} projection refused: {reason}")]
    Projection {
        occurrence: RecordedOccurrence,
        reason: &'static str,
    },
    #[error("recording intent refused: {0}")]
    Intent(&'static str),
}

pub(super) fn commit_window(
    base: &ProjectSnapshot,
    pattern: PatternId,
    source: SourceInterval,
    destination: ClipTick,
    quantization: RecordingQuantization,
) -> Result<NoteCommitWindow, RecordingError> {
    if matches!(quantization, RecordingQuantization::Grid(span) if span.as_u64() == 0) {
        return Err(RecordingError::Intent("quantization grid must be positive"));
    }
    if !base
        .document()
        .data()
        .patterns
        .iter()
        .any(|p| p.id == pattern)
    {
        return Err(RecordingError::Intent("pattern target is unavailable"));
    }
    let end = destination
        .as_u64()
        .checked_add(source.length().as_u64())
        .ok_or(RecordingError::Intent("destination interval overflows"))?;
    NoteCommitWindow::new(destination, ClipTick::new(end))
        .map_err(|_| RecordingError::Intent("destination interval is invalid"))
}
