//! Execution output/rejection backings; clocks and Script compilation are separate.
use super::*;
use std::alloc::Layout;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteMaterialStorageBytes(u64);
impl NoteMaterialStorageBytes {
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
fn bytes<T>(count: usize) -> Result<NoteMaterialStorageBytes, NoteTransformError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteTransformError::StorageLayout)?;
    u64::try_from(layout.size())
        .map(NoteMaterialStorageBytes)
        .map_err(|_| NoteTransformError::StorageLayout)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteMaterialPathSteps(usize);
impl NoteMaterialPathSteps {
    pub const fn get(self) -> usize {
        self.0
    }
    pub(super) fn for_graph(limits: NoteGridAnalysisLimits) -> Result<Self, NoteTransformError> {
        usize::try_from(limits.nodes.get())
            .ok()
            .and_then(|n| n.checked_mul(2))
            .and_then(|n| n.checked_add(1))
            .map(Self)
            .ok_or(NoteTransformError::StorageLayout)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteMaterialStorageQuote {
    peak: NoteMaterialStorageBytes,
    path: NoteMaterialPathSteps,
}
impl NoteMaterialStorageQuote {
    /// Output/merge arrays, rejection retention, temporary paths and held views.
    /// Source/partition, graph/cache/VM and clock owners require separate quotes.
    pub fn for_limits(limits: NoteTransformLimits) -> Result<Self, NoteTransformError> {
        let m = limits.material.get();
        let twice = m.checked_mul(2).ok_or(NoteTransformError::StorageLayout)?;
        let path = NoteMaterialPathSteps::for_graph(limits.graph)?;
        let paths = m
            .checked_mul(5)
            .and_then(|n| n.checked_add(2))
            .and_then(|n| n.checked_mul(path.get()))
            .ok_or(NoteTransformError::StorageLayout)?;
        let peak = bytes::<RankedMaterial>(twice)?
            .add(bytes::<NoteSourceRecord>(twice)?)?
            .add(bytes::<NoteStreamRejection>(m)?)?
            .add(bytes::<EmissionStep>(paths)?)?
            .add(bytes::<&NoteSourceRecord>(16)?)?;
        Ok(Self { peak, path })
    }
    pub const fn peak_backing_bytes(self) -> NoteMaterialStorageBytes {
        self.peak
    }
    pub const fn max_path_steps(self) -> NoteMaterialPathSteps {
        self.path
    }
}
struct RankedMaterial {
    ordinal: usize,
    record: NoteSourceRecord,
}
#[must_use]
pub(crate) struct MaterialBuffer {
    entries: Vec<RankedMaterial>,
}
impl MaterialBuffer {
    pub(crate) fn prepare(capacity: NoteMaterialCount) -> Result<Self, NoteTransformError> {
        Ok(Self {
            entries: reserve_metadata(capacity.get(), "material builder")?,
        })
    }
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
    pub(super) fn push(&mut self, record: NoteSourceRecord) -> Result<(), NoteTransformError> {
        let ordinal = self.entries.len();
        push_metadata(
            &mut self.entries,
            RankedMaterial { ordinal, record },
            "material builder",
        )
    }
    pub(crate) fn finish(mut self) -> Result<Vec<NoteSourceRecord>, NoteTransformError> {
        self.entries
            .sort_unstable_by_key(|item| (item.record.onset(), item.ordinal));
        let mut notes = reserve_metadata(self.entries.capacity(), "material output")?;
        for entry in self.entries.drain(..) {
            push_metadata(&mut notes, entry.record, "material output")?;
        }
        Ok(notes)
    }
    #[cfg(test)]
    pub(super) fn backing_bytes(&self) -> Result<NoteMaterialStorageBytes, NoteTransformError> {
        let mut total = bytes::<RankedMaterial>(self.entries.capacity())?;
        for item in &self.entries {
            total = total.add(bytes::<EmissionStep>(
                item.record.occurrence().path_capacity(),
            )?)?;
        }
        Ok(total)
    }
}
/// Insertion sort for a borrowed view whose admitted length is at most sixteen.
/// Strict comparison keeps equal pitches in their original order.
pub(crate) fn sort_held(held: &mut [&NoteSourceRecord], descending: bool) {
    for index in 1..held.len() {
        let mut slot = index;
        while slot > 0 {
            let ordering = held[slot - 1].pitch().cmp(&held[slot].pitch());
            if if descending {
                ordering.is_lt()
            } else {
                ordering.is_gt()
            } {
                held.swap(slot - 1, slot);
                slot -= 1;
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
