//! Constructor-owned tempo/projection arrays. Caller payload/map/input ownership is separate.
use super::{MusicalTick, Segment, TempoChange};
use crate::quantities::PreparedBytes;
use std::alloc::Layout;
use thiserror::Error;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TempoStorageError {
    #[error("tempo/projection backing layout overflows")]
    Layout,
    #[error("tempo/projection allocation refused for {0}")]
    Allocation(&'static str),
    #[error("tempo/projection capacity or grant violated for {0}")]
    Capacity(&'static str),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct TempoSegmentCount(usize);
impl TempoSegmentCount {
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct TempoMapStorageQuote {
    segments: TempoSegmentCount,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl TempoMapStorageQuote {
    /// Counts backing layouts without allocating or validating tempo/order.
    pub fn for_changes(changes: &[TempoChange]) -> Result<Self, TempoStorageError> {
        Self::for_change_ticks(changes.iter().copied().map(TempoChange::tick))
    }
    /// Counts a borrowed exact-size tick view without materializing changes or validating tempo/order.
    pub fn for_change_ticks(
        mut ticks: impl ExactSizeIterator<Item = MusicalTick>,
    ) -> Result<Self, TempoStorageError> {
        let count = ticks.len();
        let baseline = usize::from(ticks.next() != Some(MusicalTick::ZERO));
        let count = count
            .checked_add(baseline)
            .ok_or(TempoStorageError::Layout)?;
        let retained = bytes::<Segment>(count)?;
        Ok(Self {
            segments: TempoSegmentCount(count),
            construction: add(bytes::<TempoChange>(count)?, retained)?,
            retained,
        })
    }
    pub const fn segments(self) -> TempoSegmentCount {
        self.segments
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
pub(super) fn bytes<T>(count: usize) -> Result<PreparedBytes, TempoStorageError> {
    let layout = Layout::array::<T>(count).map_err(|_| TempoStorageError::Layout)?;
    u64::try_from(layout.size())
        .map(PreparedBytes::measured)
        .map_err(|_| TempoStorageError::Layout)
}
pub(super) fn add(
    left: PreparedBytes,
    right: PreparedBytes,
) -> Result<PreparedBytes, TempoStorageError> {
    left.get()
        .checked_add(right.get())
        .map(PreparedBytes::measured)
        .ok_or(TempoStorageError::Layout)
}
pub(super) fn reserve<T>(count: usize, name: &'static str) -> Result<Vec<T>, TempoStorageError> {
    reserve_with(count, name, |out, n| out.try_reserve_exact(n))
}
fn reserve_with<T>(
    count: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, TempoStorageError> {
    let _layout = bytes::<T>(count)?;
    #[cfg(test)]
    if count > 0 && faults::refuse() {
        return Err(TempoStorageError::Allocation(name));
    }
    let mut out = Vec::new();
    allocate(&mut out, count).map_err(|_| TempoStorageError::Allocation(name))?;
    if out.capacity() != count {
        return Err(TempoStorageError::Capacity(name));
    }
    Ok(out)
}
pub(super) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), TempoStorageError> {
    if out.len() == out.capacity() {
        return Err(TempoStorageError::Capacity(name));
    }
    out.push(value);
    Ok(())
}
pub(super) fn insert<T>(
    out: &mut Vec<T>,
    index: usize,
    value: T,
    name: &'static str,
) -> Result<(), TempoStorageError> {
    if out.len() == out.capacity() || index > out.len() {
        return Err(TempoStorageError::Capacity(name));
    }
    out.insert(index, value);
    Ok(())
}
#[cfg(test)]
pub(super) fn test_reservation_faults(failure: std::collections::TryReserveError) {
    assert_eq!(
        reserve_with::<u64>(1, "allocator", |_, _| Err(failure)),
        Err(TempoStorageError::Allocation("allocator"))
    );
    let events = crate::tests::render_allocation::count_allocs(|| {
        assert_eq!(
            reserve_with::<u64>(1, "grant", |out, n| out.try_reserve_exact(n + 1)),
            Err(TempoStorageError::Capacity("grant"))
        );
    });
    assert_eq!(events, 2);
    let events = crate::tests::render_allocation::count_allocs(|| {
        assert!(reserve::<u64>(0, "empty").unwrap().is_empty())
    });
    assert_eq!(events, 0);
}

#[cfg(test)]
pub(super) mod faults {
    use std::cell::Cell;
    thread_local! { static LEFT: Cell<Option<usize>> = const { Cell::new(None) }; }
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.with(|left| left.set(self.0));
        }
    }
    pub(super) fn refuse() -> bool {
        LEFT.with(|left| match left.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                left.set(Some(n - 1));
                false
            }
        })
    }
    pub(in crate::tempo) fn after<T>(count: usize, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|left| left.replace(Some(count))));
        let out = body();
        drop(reset);
        out
    }
}
