//! Bounded initial-list preparation; existing owner backing and inline headers are separate.
use super::*;
use crate::{
    host::mixed_targets::PlacedInputEvent,
    quantities::PreparedBytes,
    schedule::{ScheduleEventCount, ScheduleStorageError, storage as arrays},
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TokenStorageQuote {
    pub(super) events: ScheduleEventCount,
    pub(super) held: ScheduleEventCount,
    pub(super) capacity: HeldNoteCount,
    pub(super) construction: PreparedBytes,
    pub(super) retained: PreparedBytes,
}
impl TokenStorageQuote {
    pub(super) fn with_stealing(
        mut self,
        plan: &CompiledPlan,
    ) -> Result<Self, ScheduleStorageError> {
        if !plan.stealing().steals() {
            return Ok(self);
        }
        let schedule = crate::schedule::ScheduleStorageQuote::for_plan(plan, self.events)?;
        let identity = crate::identity::IdentityConstructionStorageQuote::for_plan(plan)
            .map_err(|_| ScheduleStorageError::Layout)?;
        let list = arrays::bytes::<MixedCompiledEvent>(schedule.stamped_event_capacity().get())?;
        self.retained = arrays::add(self.retained, list)?;
        for bytes in [
            list,
            schedule.construction_backing_bound(),
            identity.table_construction_backing_bound(),
        ] {
            self.construction = arrays::add(self.construction, bytes)?;
        }
        Ok(self)
    }
    pub(super) fn for_shape(
        events: ScheduleEventCount,
        capacity: HeldNoteCount,
    ) -> Result<Self, ScheduleStorageError> {
        let n = events.get();
        let c = usize::try_from(capacity.get()).map_err(|_| ScheduleStorageError::Layout)?;
        let held = ScheduleEventCount::new(n.min(c));
        let retained = arrays::add(
            arrays::bytes::<MixedCompiledEvent>(n)?,
            arrays::bytes::<MixedNoteToken>(held.get())?,
        )?;
        let mut construction = retained;
        for term in [
            arrays::bytes::<OpenNote<()>>(n)?,
            arrays::bytes::<OpenNote<MixedNoteToken>>(held.get())?,
            arrays::bytes::<bool>(c)?,
        ] {
            construction = arrays::add(construction, term)?;
        }
        Ok(Self {
            events,
            held,
            capacity,
            construction,
            retained,
        })
    }
}
/// New placement/tokenization scratch and retained initial list. Existing owner,
/// plan/input views, inline parent headers and later activation are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedInitialStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl MixedInitialStorageQuote {
    /// Pure borrowed sizing; no epoch, note identity or state is changed.
    pub fn for_owner(owner: &MixedJoinedStream) -> Result<Self, ScheduleStorageError> {
        let events = ScheduleEventCount::new(owner.control.stream.events().len());
        let capacity = HeldNoteCount::measured(owner.control.compiled_span.len);
        Self::from_token(
            events,
            TokenStorageQuote::for_shape(events, capacity)?.with_stealing(&owner.control.plan)?,
        )
    }
    /// Quote the no-stealing policy before a plan exists.
    pub fn for_shape(
        events: ScheduleEventCount,
        capacity: HeldNoteCount,
    ) -> Result<Self, ScheduleStorageError> {
        Self::from_token(events, TokenStorageQuote::for_shape(events, capacity)?)
    }
    fn from_token(
        events: ScheduleEventCount,
        token: TokenStorageQuote,
    ) -> Result<Self, ScheduleStorageError> {
        let placed = arrays::bytes::<PlacedInputEvent>(events.get())?;
        // Fallible placement/tokenization returns before the caller boxes a refusal;
        // all newly allocated books/lists have already been dropped at that point.
        let construction = arrays::add(placed, token.construction)?.max(arrays::bytes::<(
            MixedInitialPrepareError,
            MixedJoinedStream,
        )>(1)?);
        Ok(Self {
            construction,
            retained: token.retained,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_additional_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
impl MixedJoinedPrepared {
    /// Actual capacities of the initial list plus all original opening owner views.
    /// Inline parent headers and subsequent candidates remain separate.
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, CompileError> {
        let store = storage::STORAGE;
        let mut bytes = store.add(
            self.owner.control.retained_backing_bytes()?,
            self.owner.audio.retained_backing_bytes()?,
        )?;
        bytes = store.add(
            bytes,
            store.bytes::<MixedCompiledEvent>(self.events.capacity())?,
        )?;
        Ok(store.add(
            bytes,
            store.bytes::<MixedNoteToken>(self.outstanding.capacity())?,
        )?)
    }
}
