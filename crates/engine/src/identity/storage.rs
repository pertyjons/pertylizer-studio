//! Identity-construction and cold working-copy/split array storage.
use super::{LiveNote, Range, Slot};
use crate::quantities::{HeldNoteCount, PreparedBytes};
use std::alloc::Layout;
use thiserror::Error;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IdentityStorageError {
    #[error("identity-construction backing layout overflows")]
    Layout,
    #[error("identity-construction allocation refused for {0}")]
    Allocation(&'static str),
    #[error("identity-construction grant/capacity violated for {0}")]
    Capacity(&'static str),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IdentitySlotCount(usize);
impl IdentitySlotCount {
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IdentityProducerCount(usize);
impl IdentityProducerCount {
    /// A layout cardinality; source-plan validation is independent.
    pub const fn new(count: usize) -> Self {
        Self(count)
    }

    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IdentityConstructionStorageQuote {
    slots: IdentitySlotCount,
    producers: IdentityProducerCount,
    table_construction: PreparedBytes,
    table_retained: PreparedBytes,
    registry: PreparedBytes,
}
impl IdentityConstructionStorageQuote {
    /// Whole source table, including every byte of its immutable policy view.
    pub fn for_plan(plan: &crate::plan::CompiledPlan) -> Result<Self, IdentityStorageError> {
        let mut quote = Self::for_ranges(plan.note_producer_ranges())?;
        let policy = super::IdentityGroupStorageQuote::for_plan(plan)?;
        quote.table_construction = add(
            quote.table_construction,
            policy.construction_backing_bound(),
        )?;
        quote.table_retained = add(quote.table_retained, policy.retained_view_backing_bound())?;
        Ok(quote)
    }
    /// Counts exact backing layouts without allocating, validating semantics or issuing an ID.
    pub fn for_ranges(ranges: &[HeldNoteCount]) -> Result<Self, IdentityStorageError> {
        let total = ranges.iter().try_fold(0u64, |n, r| {
            n.checked_add(u64::from(r.get()))
                .ok_or(IdentityStorageError::Layout)
        })?;
        let slots = usize::try_from(total).map_err(|_| IdentityStorageError::Layout)?;
        let span_bytes = bytes::<Range>(ranges.len())?;
        Ok(Self {
            slots: IdentitySlotCount(slots),
            producers: IdentityProducerCount(ranges.len()),
            table_construction: add(bytes::<Slot>(slots)?, span_bytes)?,
            table_retained: add(bytes::<Slot>(slots)?, span_bytes)?,
            registry: add(bytes::<Option<LiveNote>>(slots)?, span_bytes)?,
        })
    }
    pub const fn slots(self) -> IdentitySlotCount {
        self.slots
    }
    pub const fn producers(self) -> IdentityProducerCount {
        self.producers
    }
    pub const fn table_construction_backing_bound(self) -> PreparedBytes {
        self.table_construction
    }
    pub const fn table_retained_backing_bound(self) -> PreparedBytes {
        self.table_retained
    }
    pub const fn registry_backing_bound(self) -> PreparedBytes {
        self.registry
    }
}
/// Complete two-producer split backing, excluding inline source-owner headers.
/// The first minter retains the original full slot allocation after truncation.
/// Each policy alias pays its complete backing, including during construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IdentitySplitStorageQuote {
    construction: PreparedBytes,
    first: PreparedBytes,
    second: PreparedBytes,
    retained: PreparedBytes,
}
impl IdentitySplitStorageQuote {
    pub fn for_plan(plan: &crate::plan::CompiledPlan) -> Result<Self, super::IdentitySplitError> {
        let policy = super::IdentityGroupStorageQuote::for_plan(plan)?;
        Self::with_policy(
            plan.note_producer_ranges(),
            policy.retained_view_backing_bound(),
            policy.construction_backing_bound(),
        )
    }
    /// Legacy range tables carry no instrument-policy backing.
    pub fn for_ranges(ranges: &[HeldNoteCount]) -> Result<Self, super::IdentitySplitError> {
        Self::with_policy(ranges, PreparedBytes::NONE, PreparedBytes::NONE)
    }
    fn with_policy(
        ranges: &[HeldNoteCount],
        policy: PreparedBytes,
        policy_construction: PreparedBytes,
    ) -> Result<Self, super::IdentitySplitError> {
        let [first, second] = ranges else {
            return Err(super::IdentitySplitError::Partition);
        };
        if first.get() == 0 || second.get() == 0 {
            return Err(super::IdentitySplitError::Partition);
        }
        let original = IdentityConstructionStorageQuote::for_ranges(ranges)?;
        let suffix = bytes::<Slot>(
            usize::try_from(second.get()).map_err(|_| IdentityStorageError::Layout)?,
        )?;
        let first = add(bytes::<Slot>(original.slots().get())?, policy)?;
        let second = add(suffix, policy)?;
        // Original table and both newly created aliases coexist at the return
        // boundary. Its range array is freed only when the original is consumed.
        let construction = add(
            add(original.table_construction_backing_bound(), suffix)?,
            add(policy_construction, add(policy, policy)?)?,
        )?;
        Ok(Self {
            construction,
            first,
            second,
            retained: add(first, second)?,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn first_minter_backing_bound(self) -> PreparedBytes {
        self.first
    }
    pub const fn second_minter_backing_bound(self) -> PreparedBytes {
        self.second
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    pub(crate) fn check_retained(
        self,
        first: &super::RangeMinter,
        second: &super::RangeMinter,
    ) -> Result<(), IdentityStorageError> {
        if first.retained_backing_bytes()? > self.first
            || second.retained_backing_bytes()? > self.second
        {
            return Err(IdentityStorageError::Capacity("split minter backing"));
        }
        Ok(())
    }
}

pub(super) fn bytes<T>(count: usize) -> Result<PreparedBytes, IdentityStorageError> {
    let layout = Layout::array::<T>(count).map_err(|_| IdentityStorageError::Layout)?;
    u64::try_from(layout.size())
        .map(PreparedBytes::measured)
        .map_err(|_| IdentityStorageError::Layout)
}
pub(super) fn add(
    left: PreparedBytes,
    right: PreparedBytes,
) -> Result<PreparedBytes, IdentityStorageError> {
    left.get()
        .checked_add(right.get())
        .map(PreparedBytes::measured)
        .ok_or(IdentityStorageError::Layout)
}
pub(super) fn reserve<T>(count: usize, name: &'static str) -> Result<Vec<T>, IdentityStorageError> {
    reserve_with(count, name, |out, n| out.try_reserve_exact(n))
}
fn reserve_with<T>(
    count: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>, IdentityStorageError> {
    let _layout = bytes::<T>(count)?;
    #[cfg(test)]
    if count > 0 && faults::refuse() {
        return Err(IdentityStorageError::Allocation(name));
    }
    let mut out = Vec::new();
    allocate(&mut out, count).map_err(|_| IdentityStorageError::Allocation(name))?;
    if !out.is_empty() || out.capacity() != count {
        return Err(IdentityStorageError::Capacity(name));
    }
    Ok(out)
}
pub(super) fn copy<T: Copy>(
    values: &[T],
    name: &'static str,
) -> Result<Vec<T>, IdentityStorageError> {
    let mut out = reserve(values.len(), name)?;
    for value in values {
        push(&mut out, *value, name)?;
    }
    Ok(out)
}
pub(super) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), IdentityStorageError> {
    if out.len() == out.capacity() {
        return Err(IdentityStorageError::Capacity(name));
    }
    out.push(value);
    Ok(())
}
#[cfg(test)]
pub(super) fn test_reservations() {
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        reserve_with::<u64>(1, "allocator", |_, _| Err(failure)),
        Err(IdentityStorageError::Allocation("allocator"))
    );
    let events = crate::tests::render_allocation::count_allocs(|| {
        assert_eq!(
            reserve_with::<u64>(1, "grant", |out, n| out.try_reserve_exact(n + 1)),
            Err(IdentityStorageError::Capacity("grant"))
        )
    });
    assert_eq!(events, 2);
    assert_eq!(
        reserve_with::<u64>(1, "nonempty", |out, n| {
            out.try_reserve_exact(n)?;
            out.push(1);
            Ok(())
        }),
        Err(IdentityStorageError::Capacity("nonempty"))
    );
}
#[cfg(test)]
pub(super) mod faults {
    use std::cell::Cell;
    thread_local! {static LEFT:Cell<Option<usize>>=const {Cell::new(None)};}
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
    pub(in crate::identity) fn after<T>(count: usize, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|left| left.replace(Some(count))));
        let out = body();
        drop(reset);
        out
    }
}
