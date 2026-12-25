//! Cold shared lifecycle arrays; caller input, plan and identity owners are separate.
use super::{OpenNote, OpenNotes, compiled_capacity};
use crate::{
    identity::NoteIdentity, plan::CompiledPlan, quantities::PreparedBytes, render::TimedEvent,
    time::PlanPosition,
};
#[cfg(test)]
use std::convert::Infallible;
use std::{alloc::Layout, collections::TryReserveError};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ScheduleStorageError {
    #[error("compiled lifecycle backing layout overflows")]
    Layout,
    #[error("compiled lifecycle allocation refused for {0}")]
    Allocation(&'static str),
    #[error("compiled lifecycle capacity violated for {0}")]
    Capacity(&'static str),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ScheduleEventCount(usize);
impl ScheduleEventCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
struct BookEntryCount(usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ScheduleStorageQuote {
    input: ScheduleEventCount,
    stamped: ScheduleEventCount,
    held: BookEntryCount,
    stolen: BookEntryCount,
    sort: ScheduleEventCount,
    validation: PreparedBytes,
    commit: PreparedBytes,
    retained: PreparedBytes,
}
impl ScheduleStorageQuote {
    /// Counts only shared stamping arrays; no allocation, validation, mint or reference issue.
    pub fn for_plan(
        plan: &CompiledPlan,
        input: ScheduleEventCount,
    ) -> Result<Self, ScheduleStorageError> {
        let (_, capacity) = compiled_capacity(plan);
        Self::for_producer(
            input,
            crate::quantities::HeldNoteCount::measured(capacity),
            plan.stealing(),
        )
    }
    /// Pre-plan backing quote for the same compiled producer metadata used by for_plan.
    pub fn for_producer(
        input: ScheduleEventCount,
        capacity: crate::quantities::HeldNoteCount,
        policy: crate::ir::StealingPolicy,
    ) -> Result<Self, ScheduleStorageError> {
        let n = input.get();
        let capacity = capacity.get();
        let held = n.min(usize::try_from(capacity).map_err(|_| ScheduleStorageError::Layout)?);
        let stealing = policy != crate::ir::StealingPolicy::None;
        let stamped = n.checked_mul(3).ok_or(ScheduleStorageError::Layout)?;
        let stolen = if stealing { n } else { 0 };
        let sort = if stealing { stamped } else { 0 };
        let validation = add(bytes::<OpenNote<()>>(n)?, bytes::<OpenNote<()>>(stolen)?)?;
        let retained = add(bytes::<TimedEvent>(stamped)?, bytes::<NoteIdentity>(held)?)?;
        let mut commit = retained;
        for backing in [
            bytes::<OpenNote<NoteIdentity>>(held)?,
            bytes::<OpenNote<NoteIdentity>>(stolen)?,
            bytes::<(u64, NoteIdentity)>(n)?,
            bytes::<TimedEvent>(sort)?,
            bytes::<PlanPosition>(sort)?,
        ] {
            commit = add(commit, backing)?;
        }
        Ok(Self {
            input,
            stamped: ScheduleEventCount::new(stamped),
            held: BookEntryCount(held),
            stolen: BookEntryCount(stolen),
            sort: ScheduleEventCount::new(sort),
            validation,
            commit,
            retained,
        })
    }
    pub const fn input_events(self) -> ScheduleEventCount {
        self.input
    }
    pub const fn stamped_event_capacity(self) -> ScheduleEventCount {
        self.stamped
    }
    pub fn construction_backing_bound(self) -> PreparedBytes {
        self.validation.max(self.commit)
    }
    pub const fn validation_backing_bound(self) -> PreparedBytes {
        self.validation
    }
    pub const fn commit_backing_bound(self) -> PreparedBytes {
        self.commit
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
pub(crate) fn bytes<T>(n: usize) -> Result<PreparedBytes, ScheduleStorageError> {
    let layout = Layout::array::<T>(n).map_err(|_| ScheduleStorageError::Layout)?;
    u64::try_from(layout.size())
        .map(PreparedBytes::measured)
        .map_err(|_| ScheduleStorageError::Layout)
}
pub(crate) fn add(
    a: PreparedBytes,
    b: PreparedBytes,
) -> Result<PreparedBytes, ScheduleStorageError> {
    a.get()
        .checked_add(b.get())
        .map(PreparedBytes::measured)
        .ok_or(ScheduleStorageError::Layout)
}
pub(crate) fn reserve<T>(n: usize, name: &'static str) -> Result<Vec<T>, ScheduleStorageError> {
    reserve_with(n, name, |v, count| v.try_reserve_exact(count))
}
fn reserve_with<T>(
    n: usize,
    name: &'static str,
    allocate: impl FnOnce(&mut Vec<T>, usize) -> Result<(), TryReserveError>,
) -> Result<Vec<T>, ScheduleStorageError> {
    let _layout = bytes::<T>(n)?;
    #[cfg(test)]
    if n > 0 && faults::refuse() {
        return Err(ScheduleStorageError::Allocation(name));
    }
    let mut out = Vec::new();
    allocate(&mut out, n).map_err(|_| ScheduleStorageError::Allocation(name))?;
    if !out.is_empty() || out.capacity() != n {
        return Err(ScheduleStorageError::Capacity(name));
    }
    Ok(out)
}
pub(crate) fn push<T>(
    out: &mut Vec<T>,
    value: T,
    name: &'static str,
) -> Result<(), ScheduleStorageError> {
    if out.len() == out.capacity() {
        return Err(ScheduleStorageError::Capacity(name));
    }
    out.push(value);
    Ok(())
}
pub(crate) fn filled<T: Copy>(
    count: usize,
    value: T,
    name: &'static str,
) -> Result<Vec<T>, ScheduleStorageError> {
    let mut out = reserve(count, name)?;
    for _ in 0..count {
        push(&mut out, value, name)?;
    }
    Ok(out)
}
pub(crate) trait BookStorage {
    type Error;
    fn insert<T>(out: &mut Vec<T>, value: T) -> Result<(), Self::Error>;
}
#[cfg(test)]
pub(super) struct Grow;
#[cfg(test)]
impl BookStorage for Grow {
    type Error = Infallible;
    fn insert<T>(out: &mut Vec<T>, value: T) -> Result<(), Self::Error> {
        out.push(value);
        Ok(())
    }
}
pub(crate) struct Fixed;
impl BookStorage for Fixed {
    type Error = ScheduleStorageError;
    fn insert<T>(out: &mut Vec<T>, value: T) -> Result<(), Self::Error> {
        push(out, value, "note book")
    }
}
pub(super) fn validation_book(
    plan: &CompiledPlan,
    count: ScheduleEventCount,
) -> Result<OpenNotes<()>, ScheduleStorageError> {
    let (_, capacity) = compiled_capacity(plan);
    fixed_book(
        count,
        crate::quantities::HeldNoteCount::measured(capacity),
        plan.stealing(),
    )
}
pub(crate) fn fixed_book(
    count: ScheduleEventCount,
    capacity: crate::quantities::HeldNoteCount,
    policy: crate::ir::StealingPolicy,
) -> Result<OpenNotes<()>, ScheduleStorageError> {
    fixed_book_for(count, capacity, policy)
}
/// Fixed arrays for a concrete tag type; callers price their OpenNote<T> layout.
pub(crate) fn fixed_book_for<T>(
    count: ScheduleEventCount,
    capacity: crate::quantities::HeldNoteCount,
    policy: crate::ir::StealingPolicy,
) -> Result<OpenNotes<T>, ScheduleStorageError> {
    let quote = ScheduleStorageQuote::for_producer(count, capacity, policy)?;
    let entries = reserve(quote.input.get(), "validation open notes")?;
    let stolen = reserve(quote.stolen.0, "validation stolen notes")?;
    Ok(OpenNotes {
        entries,
        stolen,
        capacity: capacity.get(),
        policy,
    })
}
pub(super) struct CommitBuffers {
    pub(super) stamped: Vec<TimedEvent>,
    pub(super) deferred: Vec<(u64, NoteIdentity)>,
    pub(super) scratch: Vec<TimedEvent>,
    pub(super) positions: Vec<PlanPosition>,
    pub(super) outstanding: Vec<NoteIdentity>,
}
pub(super) fn commit_storage(
    plan: &CompiledPlan,
    count: ScheduleEventCount,
) -> Result<(OpenNotes<NoteIdentity>, CommitBuffers), ScheduleStorageError> {
    let quote = ScheduleStorageQuote::for_plan(plan, count)?;
    let (_, capacity) = compiled_capacity(plan);
    let entries = reserve(quote.held.0, "commit open notes")?;
    let stolen = reserve(quote.stolen.0, "commit stolen notes")?;
    let open = OpenNotes {
        entries,
        stolen,
        capacity,
        policy: plan.stealing(),
    };
    let buffers = CommitBuffers {
        stamped: reserve(quote.stamped.get(), "stamped events")?,
        deferred: reserve(quote.input.get(), "deferred releases")?,
        scratch: reserve(quote.sort.get(), "stable sort scratch")?,
        positions: reserve(quote.sort.get(), "steal share positions")?,
        outstanding: reserve(quote.held.0, "outstanding identities")?,
    };
    Ok((open, buffers))
}
/// Bottom-up merge, choosing the left element on ties to preserve stamped order.
pub(super) fn stable_sort(
    values: &mut [TimedEvent],
    scratch: &mut Vec<TimedEvent>,
) -> Result<(), ScheduleStorageError> {
    if !scratch.is_empty() || scratch.capacity() < values.len() {
        return Err(ScheduleStorageError::Capacity("stable sort scratch"));
    }
    for value in values.iter().copied() {
        push(scratch, value, "stable sort scratch")?;
    }
    let len = values.len();
    let mut width = 1usize;
    while width < len {
        let mut start = 0;
        while start < len {
            let middle = start.saturating_add(width).min(len);
            let end = middle.saturating_add(width).min(len);
            let (mut left, mut right) = (start, middle);
            for destination in start..end {
                let a = values.get(left).filter(|_| left < middle);
                let b = values.get(right).filter(|_| right < end);
                let take_left = match (a, b) {
                    (Some(a), Some(b)) => a.envelope().time() <= b.envelope().time(),
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                    (None, None) => {
                        return Err(ScheduleStorageError::Capacity("stable sort input"));
                    }
                };
                let value = if take_left {
                    left += 1;
                    a
                } else {
                    right += 1;
                    b
                }
                .copied()
                .ok_or(ScheduleStorageError::Capacity("stable sort input"))?;
                *scratch
                    .get_mut(destination)
                    .ok_or(ScheduleStorageError::Capacity("stable sort output"))? = value;
            }
            start = end;
        }
        // Both slices have exactly len initialized elements.
        values.copy_from_slice(scratch.as_slice());
        width = width.saturating_mul(2);
    }
    Ok(())
}
#[cfg(test)]
pub(super) fn test_reservations() {
    let failure = Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err();
    assert_eq!(
        reserve_with::<u64>(1, "allocator", |_, _| Err(failure)),
        Err(ScheduleStorageError::Allocation("allocator"))
    );
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            assert_eq!(
                reserve_with::<u64>(1, "grant", |out, n| out.try_reserve_exact(n + 1)),
                Err(ScheduleStorageError::Capacity("grant"))
            );
        }),
        2
    );
    assert_eq!(
        reserve_with::<u64>(1, "nonempty", |out, n| {
            out.try_reserve_exact(n)?;
            out.push(1);
            Ok(())
        }),
        Err(ScheduleStorageError::Capacity("nonempty"))
    );
}
#[cfg(test)]
pub(crate) mod faults {
    use std::cell::Cell;
    thread_local! {static LEFT:Cell<Option<usize>>=const {Cell::new(None)};}
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.with(|v| v.set(self.0));
        }
    }
    pub(super) fn refuse() -> bool {
        LEFT.with(|v| match v.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                v.set(Some(n - 1));
                false
            }
        })
    }
    pub(crate) fn after<T>(n: usize, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|v| v.replace(Some(n))));
        let out = body();
        drop(reset);
        out
    }
}
