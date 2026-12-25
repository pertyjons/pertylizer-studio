//! Bounded authored source partition and transfer; later transforms are separate.
use super::*;
use std::alloc::Layout;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NotePartitionStorageBytes(u64);
impl NotePartitionStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    fn add(self, other: Self) -> Result<Self, NoteTransformError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(NoteTransformError::StorageLayout)
    }
}
fn bytes<T>(count: usize) -> Result<NotePartitionStorageBytes, NoteTransformError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteTransformError::StorageLayout)?;
    u64::try_from(layout.size())
        .map(NotePartitionStorageBytes)
        .map_err(|_| NoteTransformError::StorageLayout)
}
/// Authored expansion appends at most one ornament step before partitioning.
pub(super) fn for_capacity(
    count: NoteSourceCount,
) -> Result<NotePartitionStorageBytes, NoteTransformError> {
    bytes::<PartitionEntry>(count.get())?
        .add(bytes::<NoteSourceRecord>(count.get())?)?
        .add(bytes::<EmissionStep>(count.get())?)
}
impl PreparedNoteSources {
    /// Upper bound for partition construction and host transfer only. Input
    /// source bodies and subsequent transform/merge storage remain separate.
    pub fn partition_storage_quote(
        &self,
        material: NoteMaterialCount,
    ) -> Result<NotePartitionStorageBytes, NoteTransformError> {
        let count = self.ornamented().len();
        if count > material.get() {
            return Err(NoteTransformError::Material {
                node: None,
                required: NoteMaterialCount::new(count),
                capacity: material,
            });
        }
        let mut total = bytes::<PartitionEntry>(count)?.add(bytes::<NoteSourceRecord>(count)?)?;
        for note in self.ornamented() {
            total = total.add(bytes::<EmissionStep>(note.occurrence().path().len())?)?;
        }
        Ok(total)
    }
}
#[derive(Debug)]
struct PartitionEntry {
    id: NoteId,
    ordinal: usize,
    record: Option<NoteSourceRecord>,
}
#[derive(Debug)]
#[must_use]
pub(super) struct SourcePartition {
    entries: Vec<PartitionEntry>,
}
impl SourcePartition {
    pub(super) fn prepare(
        sources: &PreparedNoteSources,
        ledger: &mut Ledger<'_>,
    ) -> Result<Self, NoteTransformError> {
        let _quote = sources.partition_storage_quote(ledger.limits.material)?;
        let mut entries = reserve_metadata(sources.ornamented().len(), "source partition")?;
        for (ordinal, note) in sources.ornamented().iter().enumerate() {
            ledger.charge(None)?;
            let NoteOrigin::Authored(id) = note.occurrence().origin() else {
                return Err(NoteTransformError::Placement);
            };
            let record = note
                .try_copy()
                .map_err(|cause| NoteSourceError::Occurrence { note: id, cause })?;
            push_metadata(
                &mut entries,
                PartitionEntry {
                    id,
                    ordinal,
                    record: Some(record),
                },
                "source partition",
            )?;
        }
        entries.sort_unstable_by_key(|entry| (entry.id, entry.ordinal));
        Ok(Self { entries })
    }
    pub(super) fn take(
        &mut self,
        id: NoteId,
    ) -> Result<Option<Vec<NoteSourceRecord>>, NoteTransformError> {
        let first = self.entries.partition_point(|entry| entry.id < id);
        let end = self.entries.partition_point(|entry| entry.id <= id);
        if first == end
            || self
                .entries
                .get(first)
                .is_none_or(|entry| entry.record.is_none())
        {
            return Ok(None);
        }
        let mut notes = reserve_metadata(end - first, "partition host")?;
        let entries = self
            .entries
            .get_mut(first..end)
            .ok_or(NoteTransformError::StorageCapacity("source partition"))?;
        for entry in entries {
            let record = entry
                .record
                .take()
                .ok_or(NoteTransformError::StorageCapacity("source partition"))?;
            push_metadata(&mut notes, record, "partition host")?;
        }
        Ok(Some(notes))
    }
    #[cfg(test)]
    pub(super) fn backing_bytes(&self) -> Result<NotePartitionStorageBytes, NoteTransformError> {
        let mut total = bytes::<PartitionEntry>(self.entries.capacity())?;
        for entry in &self.entries {
            if let Some(note) = &entry.record {
                total = total.add(bytes::<EmissionStep>(note.occurrence().path_capacity())?)?;
            }
        }
        Ok(total)
    }
}

#[cfg(test)]
mod tests;
