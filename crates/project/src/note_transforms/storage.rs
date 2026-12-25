//! Fixed metadata backings; graph/source/VM/material storage is separate.
use super::*;
use std::alloc::Layout;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NotePreparationEntries(usize);
impl NotePreparationEntries {
    pub(super) const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NotePreparationStorageBytes(u64);
impl NotePreparationStorageBytes {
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
fn bytes<T>(count: usize) -> Result<NotePreparationStorageBytes, NoteTransformError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteTransformError::StorageLayout)?;
    u64::try_from(layout.size())
        .map(NotePreparationStorageBytes)
        .map_err(|_| NoteTransformError::StorageLayout)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NotePreparationStorageQuote {
    hosts: NoteSourceCount,
    entries: NotePreparationEntries,
    backing: NotePreparationStorageBytes,
}
enum ReferenceValidation {
    Required,
    Deferred,
}
impl NotePreparationStorageQuote {
    pub const fn raw_hosts(self) -> NoteSourceCount {
        self.hosts
    }
    pub const fn cache_entries(self) -> NotePreparationEntries {
        self.entries
    }
    pub const fn backing_bytes(self) -> NotePreparationStorageBytes {
        self.backing
    }
    pub(super) fn for_pattern(
        document: &ProjectDocument,
        pattern: &crate::patterns::Pattern,
        limits: NoteTransformLimits,
    ) -> Result<Self, NoteTransformError> {
        let n = pattern.notes.len();
        if n > limits.sources.get() {
            return Err(NoteSourceError::Capacity {
                required: NoteSourceCount::new(n),
                capacity: limits.sources,
            }
            .into());
        }
        Self::for_shape(
            document,
            Some(pattern),
            limits,
            ReferenceValidation::Required,
        )
    }
    /// Pure backing bound: ordinary host/reference validation remains at its
    /// original execution point. Oversized host input refuses before allocation.
    pub(super) fn for_capacity(
        document: &ProjectDocument,
        pattern: Option<&crate::patterns::Pattern>,
        limits: NoteTransformLimits,
    ) -> Result<Self, NoteTransformError> {
        Self::for_shape(document, pattern, limits, ReferenceValidation::Deferred)
    }
    fn for_shape(
        document: &ProjectDocument,
        pattern: Option<&crate::patterns::Pattern>,
        limits: NoteTransformLimits,
        validation: ReferenceValidation,
    ) -> Result<Self, NoteTransformError> {
        let n = pattern.map_or(0, |p| p.notes.len().min(limits.sources.get()));
        let h = n.checked_add(1).ok_or(NoteTransformError::StorageLayout)?;
        let nodes = usize::try_from(limits.graph.nodes.get())
            .map_err(|_| NoteTransformError::StorageLayout)?;
        let mut backing = NotePreparationStorageBytes(
            SelectedNoteIds::required_heap(NoteSourceCount::new(n))?.as_u64(),
        )
        .add(FixedMap::<GraphId, bool>::required_heap(
            NotePreparationEntries::new(n),
        )?)?
        .add(FixedMap::<GraphId, ControlGraph<'_>>::required_heap(
            NotePreparationEntries::new(h),
        )?)?
        .add(FixedMap::<GraphId, Program<'_>>::required_heap(
            NotePreparationEntries::new(h),
        )?)?
        .add(bytes::<LocalNoteTick>(n)?)?;
        for graph in pattern.into_iter().flat_map(|pattern| {
            pattern
                .note_graph
                .into_iter()
                .chain(pattern.notes.iter().filter_map(|note| note.note_graph))
        }) {
            let found = document
                .data()
                .note_graphs
                .iter()
                .find(|candidate| candidate.id == graph);
            let Some(graph_data) = found else {
                if matches!(validation, ReferenceValidation::Required) {
                    return Err(NoteGridAnalysisError::NotNoteGraph(graph).into());
                }
                continue;
            };
            let graph = graph_data;
            let entries = NotePreparationEntries::new(graph.nodes.len().min(nodes));
            backing = backing
                .add(ControlGraph::required_heap(entries)?)?
                .add(ControlGraph::required_heap(entries)?)?
                .add(bytes::<(NodeId, &NoteGridConfig)>(entries.get())?)?;
        }
        Ok(Self {
            hosts: NoteSourceCount::new(n),
            entries: NotePreparationEntries::new(h),
            backing,
        })
    }
}
pub(super) fn reserve<T>(count: usize, name: &'static str) -> Result<Vec<T>, NoteTransformError> {
    reserve_with(count, name, |buffer, count| buffer.try_reserve_exact(count))
}
fn reserve_with<T>(
    count: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, NoteTransformError> {
    let _layout = bytes::<T>(count)?;
    let mut buffer = Vec::new();
    allocate(&mut buffer, count).map_err(|_| NoteTransformError::StorageAllocation(name))?;
    if !buffer.is_empty() || buffer.capacity() != count {
        return Err(NoteTransformError::StorageCapacity(name));
    }
    Ok(buffer)
}
pub(super) fn push<T>(
    buffer: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), NoteTransformError> {
    if buffer.len() == buffer.capacity() {
        return Err(NoteTransformError::StorageCapacity(name));
    }
    buffer.push(value);
    Ok(())
}
#[derive(Debug)]
#[must_use]
pub(super) struct FixedMap<K: Ord + Copy, V> {
    entries: Vec<(K, V)>,
    name: &'static str,
}
impl<K: Ord + Copy, V> FixedMap<K, V> {
    pub(super) fn empty() -> Self {
        Self {
            entries: Vec::new(),
            name: "empty metadata",
        }
    }
    pub(super) fn required_heap(
        count: NotePreparationEntries,
    ) -> Result<NotePreparationStorageBytes, NoteTransformError> {
        bytes::<(K, V)>(count.get())
    }
    pub(super) fn prepare(
        count: NotePreparationEntries,
        name: &'static str,
    ) -> Result<Self, NoteTransformError> {
        Ok(Self {
            entries: reserve(count.get(), name)?,
            name,
        })
    }
    pub(super) fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .binary_search_by_key(key, |(key, _)| *key)
            .ok()
            .and_then(|index| self.entries.get(index))
            .map(|(_, value)| value)
    }
    pub(super) fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.iter().map(|(key, _)| key)
    }
    pub(super) fn insert(&mut self, key: K, value: V) -> Result<Option<V>, NoteTransformError> {
        match self.entries.binary_search_by_key(&key, |(key, _)| *key) {
            Ok(index) => {
                let slot = self
                    .entries
                    .get_mut(index)
                    .ok_or(NoteTransformError::StorageCapacity(self.name))?;
                Ok(Some(std::mem::replace(&mut slot.1, value)))
            }
            Err(index) => {
                if self.entries.len() == self.entries.capacity() {
                    return Err(NoteTransformError::StorageCapacity(self.name));
                }
                self.entries.insert(index, (key, value));
                Ok(None)
            }
        }
    }
    pub(super) fn into_entries(self) -> impl Iterator<Item = (K, V)> {
        self.entries.into_iter()
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = &(K, V)> {
        self.entries.iter()
    }
    #[cfg(test)]
    pub(super) fn backing_bytes(&self) -> Result<NotePreparationStorageBytes, NoteTransformError> {
        bytes::<(K, V)>(self.entries.capacity())
    }
}
impl<K: Ord + Copy, V: Copy> FixedMap<K, V> {
    pub(super) fn try_copy(&self) -> Result<Self, NoteTransformError> {
        let mut out = Self::prepare(
            NotePreparationEntries::new(self.entries.capacity()),
            self.name,
        )?;
        for &(key, value) in &self.entries {
            let _previous = out.insert(key, value)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
