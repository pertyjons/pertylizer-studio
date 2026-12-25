//! Complete authored source-body backings; not a compiler/runtime entitlement.
use super::*;
use std::alloc::Layout;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteSourceStorageBytes(u64);
impl NoteSourceStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    fn add(self, other: Self) -> Result<Self, NoteSourceError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(NoteSourceError::StorageLayout)
    }
}
fn bytes<T>(count: usize) -> Result<NoteSourceStorageBytes, NoteSourceError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteSourceError::StorageLayout)?;
    u64::try_from(layout.size())
        .map(NoteSourceStorageBytes)
        .map_err(|_| NoteSourceError::StorageLayout)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteSourceStorageQuote {
    raw: NoteSourceCount,
    expanded: NoteSourceCount,
    peak: NoteSourceStorageBytes,
    retained: NoteSourceStorageBytes,
}
impl NoteSourceStorageQuote {
    /// Shape-only bound. Successful authored preparation cannot exceed this
    /// source count; seed selection and ordinary validation remain with execution.
    /// Each array pays the full capacity independently; record getters are
    /// ceilings for this form, rather than counts of actual prepared records.
    pub fn for_capacity(capacity: NoteSourceCount) -> Result<Self, NoteSourceError> {
        Self::layout(capacity.get(), capacity.get(), capacity.get())
    }
    pub const fn raw_records(self) -> NoteSourceCount {
        self.raw
    }
    pub const fn expanded_records(self) -> NoteSourceCount {
        self.expanded
    }
    pub const fn peak_backing_bytes(self) -> NoteSourceStorageBytes {
        self.peak
    }
    pub const fn retained_backing_bytes(self) -> NoteSourceStorageBytes {
        self.retained
    }
    pub(super) fn for_pattern(
        pattern: &crate::patterns::Pattern,
        capacity: NoteSourceCount,
        seeded: Option<&SelectedNoteIds>,
    ) -> Result<Self, NoteSourceError> {
        let mut expanded = 0_usize;
        let mut paths = 0_usize;
        for note in &pattern.notes {
            if seeded.is_some_and(|selected| !selected.contains(&note.id)) {
                continue;
            }
            let hits = note
                .ornament
                .as_ref()
                .map_or(1, |o| o.count.as_u32().max(1));
            if hits > MAX_SOURCE_ORNAMENT_HITS.as_u32() {
                return Err(NoteSourceError::OrnamentCapacity {
                    note: note.id,
                    requested: OrnamentHitCount::new(hits),
                    maximum: MAX_SOURCE_ORNAMENT_HITS,
                });
            }
            expanded = expanded
                .checked_add(usize::try_from(hits).map_err(|_| NoteSourceError::CountOverflow)?)
                .ok_or(NoteSourceError::CountOverflow)?;
            paths = paths
                .checked_add(usize::try_from(hits - 1).map_err(|_| NoteSourceError::CountOverflow)?)
                .ok_or(NoteSourceError::CountOverflow)?;
        }
        let raw = pattern.notes.len();
        let required = NoteSourceCount::new(
            raw.checked_add(expanded)
                .ok_or(NoteSourceError::CountOverflow)?,
        );
        if required > capacity {
            return Err(NoteSourceError::Capacity { required, capacity });
        }
        Self::layout(raw, expanded, paths)
    }
    fn layout(raw: usize, expanded: usize, paths: usize) -> Result<Self, NoteSourceError> {
        let retained = bytes::<NoteSourceRecord>(raw)?
            .add(bytes::<NoteSourceRecord>(expanded)?)?
            .add(bytes::<EmissionStep>(paths)?)?;
        Ok(Self {
            raw: NoteSourceCount::new(raw),
            expanded: NoteSourceCount::new(expanded),
            peak: retained.add(bytes::<RankedSource>(expanded)?)?,
            retained,
        })
    }
}
pub(super) struct RankedSource {
    pub(super) ordinal: usize,
    pub(super) record: NoteSourceRecord,
}
pub(super) fn ranked(
    out: &mut Vec<RankedSource>,
    record: NoteSourceRecord,
) -> Result<(), NoteSourceError> {
    push(
        out,
        RankedSource {
            ordinal: out.len(),
            record,
        },
        "ranked sources",
    )
}
pub(super) fn reserve<T>(count: usize, name: &'static str) -> Result<Vec<T>, NoteSourceError> {
    reserve_with(count, name, |buffer, count| buffer.try_reserve_exact(count))
}
fn reserve_with<T>(
    count: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, NoteSourceError> {
    let _layout = bytes::<T>(count)?;
    let mut buffer = Vec::new();
    allocate(&mut buffer, count).map_err(|_| NoteSourceError::StorageAllocation(name))?;
    if !buffer.is_empty() || buffer.capacity() != count {
        return Err(NoteSourceError::StorageCapacity(name));
    }
    Ok(buffer)
}
pub(super) fn push<T>(
    buffer: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), NoteSourceError> {
    if buffer.len() == buffer.capacity() {
        return Err(NoteSourceError::StorageCapacity(name));
    }
    buffer.push(value);
    Ok(())
}
impl PreparedNoteSources {
    /// Actual retained capacities, including each nested occurrence path.
    pub fn backing_bytes(&self) -> Result<NoteSourceStorageBytes, NoteSourceError> {
        let mut total =
            bytes::<NoteSourceRecord>(self.raw.capacity())?
                .add(bytes::<NoteSourceRecord>(self.ornamented.capacity())?)?;
        for record in self.raw.iter().chain(&self.ornamented) {
            total = total.add(bytes::<EmissionStep>(record.occurrence.path_capacity())?)?;
        }
        Ok(total)
    }
}

/// Closed, fixed sorted seed selection; contains no source/publication authority.
#[derive(Debug)]
#[must_use]
pub(crate) struct SelectedNoteIds {
    ids: Vec<NoteId>,
}
impl SelectedNoteIds {
    pub(crate) fn required_heap(
        capacity: NoteSourceCount,
    ) -> Result<NoteSourceStorageBytes, NoteSourceError> {
        bytes::<NoteId>(capacity.get())
    }
    pub(crate) fn prepare(capacity: NoteSourceCount) -> Result<Self, NoteSourceError> {
        Ok(Self {
            ids: reserve(capacity.get(), "selected seeds")?,
        })
    }
    pub(crate) fn contains(&self, id: &NoteId) -> bool {
        self.ids.binary_search(id).is_ok()
    }
    pub(crate) fn insert(&mut self, id: NoteId) -> Result<(), NoteSourceError> {
        match self.ids.binary_search(&id) {
            Ok(_) => Ok(()),
            Err(index) => {
                if self.ids.len() == self.ids.capacity() {
                    return Err(NoteSourceError::StorageCapacity("selected seeds"));
                }
                self.ids.insert(index, id);
                Ok(())
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &NoteId> {
        self.ids.iter()
    }
}

#[cfg(test)]
mod tests;
