//! Shaping/interval output and duplicate-check backing; input material is separate.
use super::{NoteIntervalDisposition, NoteIntervalError, ShapedNoteRecord};
use crate::{note_transforms::NoteMaterialCount, occurrence::LogicalNoteOccurrence};
use std::alloc::Layout;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteIntervalStorageBytes(u64);
impl NoteIntervalStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    fn add(self, other: Self) -> Result<Self, NoteIntervalStorageError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(NoteIntervalStorageError::Layout)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NoteIntervalStorageError {
    #[error("note interval storage layout overflows")]
    Layout,
    #[error("note interval storage allocation refused for {0}")]
    Allocation(&'static str),
    #[error("note interval storage grant/capacity violated for {0}")]
    Capacity(&'static str),
    #[error("note interval occurrence copy failed: {0}")]
    Occurrence(#[from] crate::occurrence::OccurrenceError),
}
pub(crate) fn bytes<T>(count: usize) -> Result<NoteIntervalStorageBytes, NoteIntervalStorageError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteIntervalStorageError::Layout)?;
    u64::try_from(layout.size())
        .map(NoteIntervalStorageBytes)
        .map_err(|_| NoteIntervalStorageError::Layout)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteIntervalStorageQuote {
    construction: NoteIntervalStorageBytes,
    retained: NoteIntervalStorageBytes,
}
impl NoteIntervalStorageQuote {
    /// Array headers only; moved occurrence paths and error-copy bodies are separate.
    pub fn for_material(count: NoteMaterialCount) -> Result<Self, NoteIntervalStorageError> {
        let retained = bytes::<NoteIntervalDisposition>(count.get())?;
        Ok(Self {
            construction: retained
                .add(bytes::<ShapedNoteRecord>(count.get())?)?
                .add(bytes::<&LogicalNoteOccurrence>(count.get())?)?,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> NoteIntervalStorageBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> NoteIntervalStorageBytes {
        self.retained
    }
}
pub(crate) fn reserve<T>(
    count: NoteMaterialCount,
    name: &'static str,
) -> Result<Vec<T>, NoteIntervalStorageError> {
    reserve_with(count, name, |out, count| out.try_reserve_exact(count))
}
pub(crate) fn reserve_with<T>(
    count: NoteMaterialCount,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, NoteIntervalStorageError> {
    let _layout = bytes::<T>(count.get())?;
    let mut out = Vec::new();
    allocate(&mut out, count.get()).map_err(|_| NoteIntervalStorageError::Allocation(name))?;
    if !out.is_empty() || (size_of::<T>() != 0 && out.capacity() != count.get()) {
        return Err(NoteIntervalStorageError::Capacity(name));
    }
    Ok(out)
}
pub(crate) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), NoteIntervalStorageError> {
    if out.len() == out.capacity() {
        return Err(NoteIntervalStorageError::Capacity(name));
    }
    out.push(value);
    Ok(())
}
/// One owned error identity, captured with checked path and header allocation.
#[derive(Clone, PartialEq, Eq)]
#[must_use]
pub struct NoteOccurrenceDiagnostic(Box<[LogicalNoteOccurrence; 1]>);
impl NoteOccurrenceDiagnostic {
    pub fn occurrence(&self) -> &LogicalNoteOccurrence {
        &self.0[0]
    }
}
impl std::fmt::Debug for NoteOccurrenceDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.occurrence(), f)
    }
}
impl AsRef<LogicalNoteOccurrence> for NoteOccurrenceDiagnostic {
    fn as_ref(&self) -> &LogicalNoteOccurrence {
        self.occurrence()
    }
}
pub(crate) fn copy_error(
    occurrence: &LogicalNoteOccurrence,
) -> Result<NoteOccurrenceDiagnostic, NoteIntervalStorageError> {
    copy_error_with(occurrence, |out, count| out.try_reserve_exact(count))
}
pub(crate) fn copy_error_with(
    occurrence: &LogicalNoteOccurrence,
    allocate: impl FnOnce(
        &mut Vec<LogicalNoteOccurrence>,
        usize,
    ) -> Result<(), std::collections::TryReserveError>,
) -> Result<NoteOccurrenceDiagnostic, NoteIntervalStorageError> {
    let mut body = reserve_with(NoteMaterialCount::new(1), "occurrence diagnostic", allocate)?;
    push(&mut body, occurrence.try_copy()?, "occurrence diagnostic")?;
    let body = body
        .into_boxed_slice()
        .try_into()
        .map_err(|_| NoteIntervalStorageError::Capacity("occurrence diagnostic"))?;
    Ok(NoteOccurrenceDiagnostic(body))
}
pub(crate) fn check_occurrences(notes: &[ShapedNoteRecord]) -> Result<(), NoteIntervalError> {
    let mut seen =
        reserve::<&LogicalNoteOccurrence>(NoteMaterialCount::new(notes.len()), "seen occurrences")?;
    for note in notes {
        match seen.binary_search(&note.occurrence()) {
            Ok(_) => {
                return Err(NoteIntervalError::DuplicateOccurrence {
                    occurrence: copy_error(note.occurrence())?,
                });
            }
            Err(index) => {
                if seen.len() == seen.capacity() {
                    return Err(NoteIntervalStorageError::Capacity("seen occurrences").into());
                }
                seen.insert(index, note.occurrence());
            }
        }
    }
    Ok(())
}
