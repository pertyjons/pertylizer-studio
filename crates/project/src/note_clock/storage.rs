//! Exact prepared-clock backings and one bounded observed-point table.
use super::*;
use crate::note_transforms::NoteTransformWork;
use std::alloc::Layout;

pub(super) type TempoPoint = (ProjectClockPoint, TempoBpm, TempoShape);
pub(super) type ObservedPoint = (ProjectClockPoint, ProjectClockSeconds);
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteClockStorageBytes(u64);
impl NoteClockStorageBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    fn add(self, other: Self) -> Result<Self, NoteClockError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(NoteClockError::StorageLayout)
    }
}
pub(super) fn bytes<T>(count: usize) -> Result<NoteClockStorageBytes, NoteClockError> {
    let layout = Layout::array::<T>(count).map_err(|_| NoteClockError::StorageLayout)?;
    u64::try_from(layout.size())
        .map(NoteClockStorageBytes)
        .map_err(|_| NoteClockError::StorageLayout)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteClockStorageQuote {
    count: NoteClockSegmentCount,
    peak: NoteClockStorageBytes,
    retained: NoteClockStorageBytes,
}
impl NoteClockStorageQuote {
    /// Storage only; an unused clock must not validate transport capacity early.
    pub fn for_capacity(capacity: NoteClockSegmentCount) -> Result<Self, NoteClockError> {
        let retained = bytes::<Segment>(capacity.get())?;
        Ok(Self {
            count: capacity,
            peak: bytes::<TempoPoint>(capacity.get())?.add(retained)?,
            retained,
        })
    }
    pub const fn segments(self) -> NoteClockSegmentCount {
        self.count
    }
    pub const fn peak_backing_bytes(self) -> NoteClockStorageBytes {
        self.peak
    }
    pub const fn retained_backing_bytes(self) -> NoteClockStorageBytes {
        self.retained
    }
    pub(super) fn for_document(
        document: &ProjectDocument,
        capacity: NoteClockSegmentCount,
    ) -> Result<Self, NoteClockError> {
        let transport = &document.data().transport;
        let baseline = transport
            .tempo_changes
            .first()
            .is_none_or(|change| change.at.as_u64() != 0);
        let count = transport
            .tempo_changes
            .len()
            .checked_add(usize::from(baseline))
            .ok_or(NoteClockError::CountOverflow)?;
        if count > capacity.get() {
            return Err(NoteClockError::Capacity {
                required: NoteClockSegmentCount::new(count),
                capacity,
            });
        }
        Self::for_capacity(NoteClockSegmentCount::new(count))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteClockObservationCount(usize);
impl NoteClockObservationCount {
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteClockObservationStorageQuote {
    count: NoteClockObservationCount,
    backing: NoteClockStorageBytes,
}
impl NoteClockObservationStorageQuote {
    /// One origin plus three bracket points per charged physical step; three
    /// points per charged lookahead. Tables are sequential within one render.
    pub fn for_work(work: NoteTransformWork) -> Result<Self, NoteClockError> {
        let count = work
            .get()
            .checked_mul(4)
            .ok_or(NoteClockError::StorageLayout)?;
        Ok(Self {
            count: NoteClockObservationCount(count),
            backing: bytes::<ObservedPoint>(count)?,
        })
    }
    pub const fn observations(self) -> NoteClockObservationCount {
        self.count
    }
    pub const fn backing_bytes(self) -> NoteClockStorageBytes {
        self.backing
    }
}
pub(super) fn reserve<T>(count: usize, name: &'static str) -> Result<Vec<T>, NoteClockError> {
    reserve_with(count, name, |out, count| out.try_reserve_exact(count))
}
fn reserve_with<T>(
    count: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, NoteClockError> {
    let _layout = bytes::<T>(count)?;
    let mut out = Vec::new();
    allocate(&mut out, count).map_err(|_| NoteClockError::StorageAllocation(name))?;
    if !out.is_empty() || out.capacity() != count {
        return Err(NoteClockError::StorageCapacity(name));
    }
    Ok(out)
}
pub(super) fn push<T>(out: &mut Vec<T>, item: T, name: &'static str) -> Result<(), NoteClockError> {
    if out.len() == out.capacity() {
        return Err(NoteClockError::StorageCapacity(name));
    }
    out.push(item);
    Ok(())
}
impl PreparedProjectNoteClock {
    pub fn backing_bytes(&self) -> Result<NoteClockStorageBytes, NoteClockError> {
        bytes::<Segment>(self.segments.capacity())
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct QueryTrace {
    pub(super) lookups: usize,
    pub(super) insertions: usize,
    pub(super) tables: usize,
    pub(super) max_len: usize,
    pub(super) max_capacity: usize,
}
#[cfg(test)]
thread_local! { static QUERY_TRACE: std::cell::Cell<Option<QueryTrace>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
pub(super) fn begin_trace() {
    QUERY_TRACE.with(|trace| trace.set(Some(QueryTrace::default())));
}
#[cfg(test)]
pub(super) fn end_trace() -> QueryTrace {
    QUERY_TRACE.with(|trace| trace.take().unwrap())
}
#[cfg(test)]
fn trace(update: impl FnOnce(&mut QueryTrace)) {
    QUERY_TRACE.with(|trace| {
        if let Some(mut value) = trace.get() {
            update(&mut value);
            trace.set(Some(value));
        }
    });
}
#[cfg(test)]
pub(super) fn trace_get() {
    trace(|t| t.lookups += 1);
}
#[cfg(test)]
pub(super) fn trace_insert(len: usize) {
    trace(|t| {
        t.insertions += 1;
        t.max_len = t.max_len.max(len);
    });
}
#[cfg(test)]
pub(super) fn trace_new(capacity: usize) {
    trace(|t| {
        t.tables += 1;
        t.max_capacity = t.max_capacity.max(capacity);
    });
}
