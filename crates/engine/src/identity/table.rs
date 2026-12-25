//! The identity table's construction and off-thread producer helpers.
//!
//! Off the audio thread. `HOST-INV-009` puts the atomic slot-hold-identity acquisition at
//! the live boundary, and construction allocates — which is why the resolving half lives in
//! `hot.rs`: the real-time purity region is file-granular and admits no mixed file.
//! The exclusive authored source also uses bounded `mint_keyed` there.

use super::{
    CompiledRangeMinter, INDEX_SPACE, IdentityError, IdentityTable, LiveNotes, LiveRangeMinter,
    NoteIdentity, PRODUCER_SPACE, ProducerId, Range, RangeMinter, Slot, TableId, issue_table_id,
};
use super::{IdentityStorageError, storage};
use crate::quantities::HeldNoteCount;

/// The disjoint index spans a producer list implies, in declaration order.
///
/// Shared by both identity halves rather than written twice. They must agree exactly —
/// [`IdentityTable`] mints inside a producer's span and [`LiveNotes`] clears inside the same
/// one — and two loops computing one partition is how they come to disagree.
fn producer_spans(producer_ranges: &[HeldNoteCount]) -> Result<Vec<Range>, IdentityStorageError> {
    let mut ranges = storage::reserve(producer_ranges.len(), "producer spans")?;
    let mut start = 0_u32;
    for range in producer_ranges {
        storage::push(
            &mut ranges,
            Range {
                start,
                len: range.get(),
            },
            "producer spans",
        )?;
        start = start.saturating_add(range.get());
    }
    Ok(ranges)
}

impl IdentityTable {
    /// Lower the ceiling before the first mint to exercise retirement paths.
    #[cfg(all(test, feature = "simulated-ingress"))]
    pub(crate) fn set_generation_ceiling_for_test(&mut self, ceiling: u32) {
        assert_eq!(self.minted, 0, "set the test ceiling before minting");
        self.generation_ceiling = ceiling;
    }

    /// Split only a fresh two-producer table into disjoint absolute-index minters.
    /// A refusal returns the intact table, including any outstanding obligations.
    /// The caller must choose which producer is compiled before exposing either owner.
    pub(crate) fn split_fresh_two(
        self,
    ) -> Result<(RangeMinter, RangeMinter), (super::IdentitySplitError, Self)> {
        let [first, second] = self.ranges.as_slice() else {
            return Err((super::IdentitySplitError::Partition, self));
        };
        let Some(first_end) = first.start.checked_add(first.len) else {
            return Err((super::IdentitySplitError::Partition, self));
        };
        let Some(second_end) = second.start.checked_add(second.len) else {
            return Err((super::IdentitySplitError::Partition, self));
        };
        let Ok(end) = usize::try_from(second_end) else {
            return Err((super::IdentitySplitError::Partition, self));
        };
        if self.live != 0
            || self.retired != 0
            || self.minted != 0
            || first.start != 0
            || first.len == 0
            || second.len == 0
            || second.start != first_end
            || second_end > INDEX_SPACE
            || end != self.slots.len()
        {
            return Err((super::IdentitySplitError::Partition, self));
        }
        let Ok(split) = usize::try_from(second.start) else {
            return Err((super::IdentitySplitError::Partition, self));
        };
        let Some(suffix) = self.slots.get(split..) else {
            return Err((super::IdentitySplitError::Partition, self));
        };
        let second_slots = match storage::copy(suffix, "split identity slots") {
            Ok(slots) => slots,
            Err(error) => return Err((super::IdentitySplitError::Storage(error), self)),
        };
        let mut first_slots = self.slots;
        first_slots.truncate(split);
        let make = |producer, span, slots| RangeMinter {
            group_policy: self.group_policy.as_ref().map(std::sync::Arc::clone),
            id: self.id,
            producer,
            span,
            slots,
            generation_ceiling: self.generation_ceiling,
            retired: 0,
            live: 0,
            minted: 0,
        };
        Ok((
            make(ProducerId::new(0), *first, first_slots),
            make(ProducerId::new(1), *second, second_slots),
        ))
    }

    /// Build a table whose producers get disjoint ranges, in the order given.
    ///
    /// `max_held_notes` is the profile's, and the relation against the index space is
    /// checked here rather than assumed — `max_held_notes` is otherwise constrained only to
    /// be nonzero, so nothing else would catch a profile that can hold more notes than it
    /// can name.
    pub fn new(
        max_held_notes: HeldNoteCount,
        producer_ranges: &[HeldNoteCount],
    ) -> Result<Self, IdentityError> {
        Self::with_generation_ceiling(max_held_notes, producer_ranges, u32::MAX)
    }

    /// Build a table from ranges plan admission has already checked.
    ///
    /// No `max_held_notes` argument, because the relation it guards is already established
    /// upstream: profile construction refuses `max_held_notes` above the index space, and
    /// plan admission refuses a producer set whose ranges outrun `max_held_notes`. Asking
    /// for the figure again here would invite a caller to supply a different one, and two
    /// answers to one question is how they come to disagree.
    pub fn from_admitted_ranges(producer_ranges: &[HeldNoteCount]) -> Result<Self, IdentityError> {
        Self::with_generation_ceiling(
            HeldNoteCount::measured(INDEX_SPACE),
            producer_ranges,
            u32::MAX,
        )
    }

    /// Use the actual admitted plan's sealed target map and producer shares.
    /// Callers reserve the complete construction quote before invoking this.
    pub fn from_admitted_plan(plan: &crate::plan::CompiledPlan) -> Result<Self, IdentityError> {
        let group_policy = super::groups::GroupPolicy::prepare(plan)?;
        let mut table = Self::from_admitted_ranges(plan.note_producer_ranges())?;
        table.group_policy = group_policy;
        Ok(table)
    }

    /// The same, with the generation ceiling named.
    ///
    /// The ceiling is what decides how long a stream runs before indices begin retiring —
    /// a liveness property, not a safety one, since a generation value is never reused
    /// whatever the ceiling is.
    pub fn with_generation_ceiling(
        max_held_notes: HeldNoteCount,
        producer_ranges: &[HeldNoteCount],
        generation_ceiling: u32,
    ) -> Result<Self, IdentityError> {
        if producer_ranges.len() > PRODUCER_SPACE {
            return Err(IdentityError::TooManyProducers {
                count: producer_ranges.len(),
                available: PRODUCER_SPACE,
            });
        }
        if max_held_notes.get() > INDEX_SPACE {
            return Err(IdentityError::IndexSpaceBelowHeldNotes {
                available: INDEX_SPACE,
                needed: max_held_notes,
            });
        }

        let mut needed: u64 = 0;
        for range in producer_ranges {
            needed = needed.saturating_add(u64::from(range.get()));
        }
        if needed > u64::from(INDEX_SPACE) {
            return Err(IdentityError::RangesExceedIndexSpace {
                needed,
                available: INDEX_SPACE,
            });
        }

        let id = issue_table_id().ok_or(IdentityError::TableSpaceExhausted)?;
        // Refused rather than substituted with zero: an empty table would pass construction
        // and fail every mint, which is worse than a construction that says it cannot.
        let total =
            usize::try_from(needed).map_err(|_| IdentityError::ExtentUnallocatable { needed })?;
        let ranges = producer_spans(producer_ranges)?;
        let mut slots = storage::reserve(total, "identity slots")?;
        for _ in 0..total {
            storage::push(
                &mut slots,
                Slot::Free { next_generation: 0 },
                "identity slots",
            )?;
        }

        Ok(Self {
            group_policy: None,
            id,
            slots,
            ranges,
            generation_ceiling,
            retired: 0,
            live: 0,
            minted: 0,
        })
    }

    /// Full retained table/policy view, excluding the inline owner. An aliased
    /// immutable policy still pays its complete body and array backing here.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, IdentityStorageError> {
        let arrays = storage::add(
            storage::bytes::<Slot>(self.slots.capacity())?,
            storage::bytes::<Range>(self.ranges.capacity())?,
        )?;
        storage::add(
            arrays,
            self.group_policy
                .as_ref()
                .map_or(Ok(crate::quantities::PreparedBytes::NONE), |policy| {
                    policy.retained_backing_bytes()
                })?,
        )
    }
    /// A raw legacy partition must not substitute for a plan-bound group policy.
    pub(crate) fn matches_group_policy(&self, plan: &crate::plan::CompiledPlan) -> bool {
        match &self.group_policy {
            Some(policy) => plan.has_voice_group_policy() && policy.plan_id() == plan.id(),
            None => !plan.has_voice_group_policy(),
        }
    }

    /// This table's identity.
    pub const fn id(&self) -> TableId {
        self.id
    }

    /// Additional array backing for a copy, excluding the inherited source owner.
    pub(crate) fn working_copy_backing_bound(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, IdentityStorageError> {
        let arrays = storage::add(
            storage::bytes::<Slot>(self.slots.len())?,
            storage::bytes::<Range>(self.ranges.len())?,
        )?;
        storage::add(
            arrays,
            self.group_policy
                .as_ref()
                .map_or(Ok(crate::quantities::PreparedBytes::NONE), |policy| {
                    policy.retained_backing_bytes()
                })?,
        )
    }

    /// A working copy, for an operation that must either complete or leave nothing behind.
    ///
    /// **Not a general clone, and deliberately not `Clone`.** The copy carries the same
    /// [`TableId`], so two of these alive at once would both answer to occurrences the other
    /// minted. The only sanctioned use is commit-or-discard: take a copy, do the whole
    /// operation on it, and either assign it back or drop it. `stamp_compiled` is the caller,
    /// and it needs this because minting is what fails — a list can pair correctly and still
    /// exceed the producer's range, so a check before the first mint cannot catch every case
    /// without reimplementing allocation. Restoring by releasing what was minted would not
    /// restore: a release advances the generation, and the paired releases the aborted list
    /// already performed are not recoverable that way.
    pub(crate) fn working_copy(&self) -> Result<Self, IdentityStorageError> {
        let _backing_bound = self.working_copy_backing_bound()?;
        let slots = storage::copy(&self.slots, "working identity slots")?;
        let ranges = storage::copy(&self.ranges, "working producer spans")?;
        Ok(Self {
            group_policy: self.group_policy.as_ref().map(std::sync::Arc::clone),
            id: self.id,
            slots,
            ranges,
            generation_ceiling: self.generation_ceiling,
            retired: self.retired,
            live: self.live,
            minted: self.minted,
        })
    }

    /// How many indices this table has retired.
    pub const fn retired(&self) -> u64 {
        self.retired
    }

    /// How many notes are live.
    pub const fn live(&self) -> u32 {
        self.live
    }

    /// Mint an identity for `producer`, or say why it cannot.
    ///
    /// Records the node the occurrence plays, which is what lets a release carry the
    /// identity alone: the node was named here, at the note-on, so nothing later has to.
    ///
    /// Takes the lowest free index in the producer's range. Lowest rather than round-robin
    /// because retirement makes the two differ in a way that matters: round-robin would
    /// spread generation consumption evenly and retire every index at about the same time,
    /// while taking the lowest concentrates reuse and leaves the upper part of the range
    /// fresh for longer.
    pub fn mint(
        &mut self,
        producer: ProducerId,
        note: crate::plan::NoteSlot,
    ) -> Result<NoteIdentity, IdentityError> {
        self.mint_keyed(producer, note, crate::quantities::MidiNote::MIN)
    }

    /// Build the successor of this table, refusing while it still holds obligations.
    ///
    /// `SOUND-INV-017`'s rebuild rule, and ADR-0046 clause 3 is why it is a refusal rather
    /// than a reset: rejecting the eventual release would refuse an accepted obligation, and
    /// stranding it would leave a note nothing can release. Refusing the rebuild breaks
    /// neither. Compatible plan continuation retains this actual table; a whole-owner
    /// reset ends the outgoing owner's obligations under its own table. Neither path
    /// needs to lift this in-place rebuild refusal.
    /// **Borrows rather than consumes**, and that is not a style choice. A consuming
    /// signature that returns only an error drops the table on refusal — which strands
    /// exactly the obligations the refusal exists to preserve. An independent review found
    /// that in the first version of this method.
    ///
    /// What this cannot prevent is a caller dropping a live table and calling
    /// [`Self::new`]. Enforcing that needs an owner outliving both tables, which is the
    /// same gap the publication arbiter's identity records: a type can refuse the operation
    /// it is asked to perform, not one it is never told about.
    pub fn rebuild(
        &self,
        max_held_notes: HeldNoteCount,
        producer_ranges: &[HeldNoteCount],
    ) -> Result<Self, IdentityError> {
        if self.live > 0 {
            return Err(IdentityError::RebuildWithObligationsOutstanding {
                table: self.id,
                outstanding: self.live,
            });
        }
        if self.group_policy.is_some() {
            return Err(IdentityError::GroupRebuildRequiresPlan);
        }
        Self::with_generation_ceiling(max_held_notes, producer_ranges, self.generation_ceiling)
    }
}

impl RangeMinter {
    #[cfg(test)]
    fn untouched_for_test(&self) -> bool {
        self.minted == 0
            && self.live == 0
            && self.retired == 0
            && self
                .slots
                .iter()
                .all(|slot| *slot == Slot::Free { next_generation: 0 })
    }

    pub(super) fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, IdentityStorageError> {
        storage::add(
            storage::bytes::<Slot>(self.slots.capacity())?,
            self.group_policy
                .as_ref()
                .map_or(Ok(crate::quantities::PreparedBytes::NONE), |policy| {
                    policy.retained_backing_bytes()
                })?,
        )
    }

    /// Off-thread classification of the occurrences this range still holds.
    fn live_identities(&self) -> Vec<NoteIdentity> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(offset, slot)| {
                let Slot::Live { generation, .. } = slot else {
                    return None;
                };
                let absolute = self.span.start.checked_add(u32::try_from(offset).ok()?)?;
                Some(NoteIdentity {
                    table: self.id,
                    index: u16::try_from(absolute).ok()?,
                    generation: *generation,
                })
            })
            .collect()
    }
}

impl CompiledRangeMinter {
    /// Complete slot and immutable policy backing for this independent source
    /// view. Inline headers belong to the enclosing owner; sharing gives no discount.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, IdentityStorageError> {
        self.0.retained_backing_bytes()
    }

    pub(crate) const fn from_partition(partition: RangeMinter) -> Self {
        Self(partition)
    }

    /// The compiled occurrences still minted, for off-thread teardown classification.
    /// There is no copy: in a mixed owner this value stays with the audio half.
    pub(crate) fn live_identities(&self) -> Vec<NoteIdentity> {
        self.0.live_identities()
    }

    /// Whether this range has never minted: every index free at its first generation.
    /// A withdrawn or refused mixed candidate must leave it so.
    #[cfg(test)]
    pub(crate) fn untouched_for_test(&self) -> bool {
        self.0.untouched_for_test()
    }

    /// This mixed stream's table identity.
    pub const fn id(&self) -> TableId {
        self.0.id
    }

    /// The producer whose range this minter alone owns.
    pub const fn producer(&self) -> ProducerId {
        self.0.producer
    }

    pub(crate) const fn span(&self) -> Range {
        self.0.span
    }
}

impl LiveRangeMinter {
    #[cfg(all(test, feature = "mixed-transfer-rehearsal"))]
    pub(crate) fn untouched_for_test(&self) -> bool {
        self.0.untouched_for_test()
    }

    /// Complete slot and immutable policy backing for this independent source
    /// view. Inline headers belong to the enclosing owner; sharing gives no discount.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, IdentityStorageError> {
        self.0.retained_backing_bytes()
    }

    pub(crate) const fn from_partition(partition: RangeMinter) -> Self {
        Self(partition)
    }

    /// This mixed stream's table identity.
    pub const fn id(&self) -> TableId {
        self.0.id
    }

    /// The producer whose range this minter alone owns.
    pub const fn producer(&self) -> ProducerId {
        self.0.producer
    }

    pub(crate) const fn span(&self) -> Range {
        self.0.span
    }

    /// Off-thread classification of occurrences still held by the private rehearsal.
    #[cfg(all(test, feature = "simulated-ingress"))]
    pub(crate) fn live_identities_for_test(&self) -> Vec<NoteIdentity> {
        self.0.live_identities()
    }

    /// Force the first released generation to retire for a bounded rehearsal.
    #[cfg(all(test, feature = "simulated-ingress"))]
    pub(crate) fn retire_first_generation_for_test(&mut self) {
        assert_eq!(
            self.0.minted, 0,
            "generation ceiling changes only before mint"
        );
        self.0.generation_ceiling = 0;
    }
}

impl LiveNotes {
    #[cfg(test)]
    pub(crate) fn shorten_producer_range_for_test(&mut self, producer: ProducerId) {
        if let Some(range) = self.ranges.get_mut(usize::from(producer.as_u16())) {
            range.len = range.len.saturating_sub(1);
        }
    }

    #[cfg(test)]
    pub(crate) fn restore_producer_range_for_test(&mut self, producer: ProducerId, span: Range) {
        if let Some(range) = self.ranges.get_mut(usize::from(producer.as_u16())) {
            *range = span;
        }
    }

    /// A registry for the occurrences a table with these ranges can mint.
    ///
    /// Takes the minting table's [`TableId`] rather than issuing one: an occurrence carries
    /// the id of the table that minted it, and the renderer's foreign check compares against
    /// this. Two ids would make every one of its own events look foreign.
    ///
    /// Sized to the whole partition, so `admit` is an indexed write that cannot grow and
    /// cannot fail for want of room.
    pub fn for_ranges(
        id: TableId,
        producer_ranges: &[super::super::quantities::HeldNoteCount],
    ) -> Result<Self, IdentityError> {
        let mut needed: u64 = 0;
        for range in producer_ranges {
            needed = needed.saturating_add(u64::from(range.get()));
        }
        if needed > u64::from(INDEX_SPACE) {
            return Err(IdentityError::RangesExceedIndexSpace {
                needed,
                available: INDEX_SPACE,
            });
        }
        let total =
            usize::try_from(needed).map_err(|_| IdentityError::ExtentUnallocatable { needed })?;
        let mut slots = storage::reserve(total, "live slots")?;
        for _ in 0..total {
            storage::push(&mut slots, None, "live slots")?;
        }
        let ranges = producer_spans(producer_ranges)?;
        Ok(Self { id, slots, ranges })
    }

    /// Actual retained backing capacities of both arrays, excluding the inline owner.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, IdentityStorageError> {
        storage::add(
            storage::bytes::<Option<super::LiveNote>>(self.slots.capacity())?,
            storage::bytes::<Range>(self.ranges.capacity())?,
        )
    }
    /// Mutable slot/range bytes for the renderer's resource report. The immutable
    /// instrument policy is accounted separately by full source/host quotes.
    ///
    /// Both allocations, not only the slots: the registry keeps its own copy of the producer
    /// spans so a scoped mass release can resolve a producer on the audio thread, and a
    /// figure that omitted them would understate the registry by exactly that table.
    pub const fn storage_bytes(&self) -> usize {
        self.slots.len() * size_of::<Option<super::LiveNote>>()
            + self.ranges.len() * size_of::<Range>()
    }
}

impl IdentityTable {
    /// Mutable slot/range bytes for the renderer's resource report. Full host
    /// retention also includes the immutable instrument policy view.
    ///
    /// The twin of [`LiveNotes::storage_bytes`], and it exists so that admission's budget has
    /// something to be checked *against*. `render::identity_bytes` predicts what the two
    /// halves take; these two report what they took. Without both, the prediction can only be
    /// tested by restating its own formula, which is not a test.
    pub const fn storage_bytes(&self) -> usize {
        self.slots.len() * size_of::<Slot>() + self.ranges.len() * size_of::<Range>()
    }
}

#[cfg(feature = "simulated-ingress")]
impl IdentityTable {
    pub(crate) fn can_continue_plan(&self, from: crate::plan::PlanId, note_count: usize) -> bool {
        self.group_policy.is_none()
            && self.slots.iter().all(|slot| match slot {
                Slot::Live { note, .. } => note.plan() == from && note.index() < note_count,
                Slot::Free { .. } | Slot::Retired => true,
            })
    }

    pub(crate) fn can_continue_notes(
        &self,
        bindings: &crate::plan::note_binding::NoteBindings,
    ) -> bool {
        self.group_policy.is_none()
            && self.slots.iter().all(|slot| match slot {
                Slot::Live { note, .. } => bindings.accepts_note(*note),
                Slot::Free { .. } | Slot::Retired => true,
            })
    }

    /// The caller preflights every actual slot against the immutable authored map.
    pub(crate) fn continue_note_bindings(
        &mut self,
        bindings: &crate::plan::note_binding::NoteBindings,
    ) {
        for slot in &mut self.slots {
            if let Slot::Live { note, .. } = slot {
                bindings.apply_note(note);
            }
        }
    }
}
