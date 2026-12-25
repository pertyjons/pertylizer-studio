//! The identity table's audio-thread path: resolving and releasing.
//!
//! Like the other `hot.rs` files, this one may not allocate, lock, perform I/O, log, or
//! panic. It indexes storage the table already holds and writes nothing new.
//!
//! The exclusive authored source also mints here after taking ownership of both halves.

use super::{
    CompiledRangeMinter, IdentityError, IdentityTable, LiveNote, LiveNotes, LiveRangeMinter,
    NoteIdentity, OrphanCause, ProducerId, Range, RangeMinter, ReleaseScope, Resolution, Slot,
};
use crate::plan::NoteSlot;
use crate::quantities::HeldNoteCount;

impl RangeMinter {
    fn mint_keyed(
        &mut self,
        note: NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Result<NoteIdentity, IdentityError> {
        let range = self.group_policy.as_ref().map_or(Ok(self.span), |policy| {
            policy.note_range(self.producer, note)
        })?;
        let local_start = range
            .start
            .checked_sub(self.span.start)
            .ok_or(IdentityError::GroupPolicyLayout)?;
        if local_start
            .checked_add(range.len)
            .is_none_or(|end| end > self.span.len)
        {
            return Err(IdentityError::GroupPolicyLayout);
        }
        for offset in 0..range.len {
            let Some(slot) = usize::try_from(local_start.saturating_add(offset))
                .ok()
                .and_then(|offset| self.slots.get_mut(offset))
            else {
                break;
            };
            let Some(index) = range.start.checked_add(offset) else {
                break;
            };
            let Ok(index) = u16::try_from(index) else {
                break;
            };
            if let Slot::Free { next_generation } = *slot {
                let sequence = self.minted;
                self.minted = self.minted.saturating_add(1);
                *slot = Slot::Live {
                    generation: next_generation,
                    note,
                    key,
                    sequence,
                };
                self.live = self.live.saturating_add(1);
                return Ok(NoteIdentity {
                    table: self.id,
                    index,
                    generation: next_generation,
                });
            }
        }
        let mut retired = 0_u32;
        for offset in 0..range.len {
            if matches!(
                usize::try_from(local_start.saturating_add(offset))
                    .ok()
                    .and_then(|offset| self.slots.get(offset)),
                Some(Slot::Retired)
            ) {
                retired = retired.saturating_add(1);
            }
        }
        if let Some(policy) = &self.group_policy {
            return Err(policy.note_capacity_error(self.producer, note, retired));
        }
        let admitted = HeldNoteCount::measured(self.span.len);
        if retired == 0 {
            Err(IdentityError::ProducerOverEmitted {
                producer: self.producer,
                admitted,
            })
        } else {
            Err(IdentityError::ProducerRangeEroded {
                producer: self.producer,
                admitted,
                retired,
            })
        }
    }

    fn resolve(&self, identity: NoteIdentity) -> Resolution {
        if identity.table != self.id {
            return Resolution::ForeignTable {
                minted_by: identity.table,
            };
        }
        let absolute = u32::from(identity.index);
        let Some(offset) = absolute.checked_sub(self.span.start) else {
            return Resolution::Orphan(OrphanCause::FreeIndex);
        };
        if offset >= self.span.len {
            return Resolution::Orphan(OrphanCause::FreeIndex);
        }
        match usize::try_from(offset)
            .ok()
            .and_then(|offset| self.slots.get(offset))
        {
            Some(Slot::Live { generation, .. }) if *generation == identity.generation => {
                Resolution::Live
            }
            Some(Slot::Live { .. }) => Resolution::Orphan(OrphanCause::SupersededGeneration),
            Some(Slot::Retired) => Resolution::Orphan(OrphanCause::RetiredIndex),
            Some(Slot::Free { .. }) | None => Resolution::Orphan(OrphanCause::FreeIndex),
        }
    }

    fn release(&mut self, identity: NoteIdentity) -> Resolution {
        let resolution = self.resolve(identity);
        if resolution != Resolution::Live {
            return resolution;
        }
        self.release_resolved(identity);
        resolution
    }

    /// The caller has resolved this exact generation while holding the exclusive minter.
    fn release_resolved(&mut self, identity: NoteIdentity) {
        let offset = u32::from(identity.index).saturating_sub(self.span.start);
        if let Some(slot) = usize::try_from(offset)
            .ok()
            .and_then(|offset| self.slots.get_mut(offset))
        {
            *slot = if identity.generation >= self.generation_ceiling {
                self.retired = self.retired.saturating_add(1);
                Slot::Retired
            } else {
                Slot::Free {
                    next_generation: identity.generation.saturating_add(1),
                }
            };
            self.live = self.live.saturating_sub(1);
        }
    }
}

impl CompiledRangeMinter {
    pub(crate) fn mint_lane(
        &mut self,
        offset: u16,
        note: NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Result<NoteIdentity, IdentityError> {
        let local = usize::from(offset);
        let index = self
            .0
            .span
            .start
            .checked_add(u32::from(offset))
            .and_then(|i| u16::try_from(i).ok())
            .ok_or(IdentityError::GroupPolicyLayout)?;
        if let Some(policy) = &self.0.group_policy {
            let span = policy.note_range(self.0.producer, note)?;
            if u32::from(index) < span.start || u32::from(index) - span.start >= span.len {
                return Err(IdentityError::GroupPolicyLayout);
            }
        }
        let slot = self
            .0
            .slots
            .get_mut(local)
            .ok_or(IdentityError::GroupPolicyLayout)?;
        let admitted = HeldNoteCount::measured(self.0.span.len);
        let producer = self.0.producer;
        let next_generation = match *slot {
            Slot::Free { next_generation } => next_generation,
            Slot::Live { .. } => {
                return Err(IdentityError::ProducerOverEmitted { producer, admitted });
            }
            Slot::Retired => {
                return Err(IdentityError::ProducerRangeEroded {
                    producer,
                    admitted,
                    retired: u32::try_from(self.0.retired).unwrap_or(u32::MAX),
                });
            }
        };
        *slot = Slot::Live {
            generation: next_generation,
            note,
            key,
            sequence: self.0.minted,
        };
        self.0.minted = self.0.minted.saturating_add(1);
        self.0.live = self.0.live.saturating_add(1);
        Ok(NoteIdentity {
            table: self.0.id,
            index,
            generation: next_generation,
        })
    }

    /// Mint only inside this control's compiled producer range.
    pub fn mint_keyed(
        &mut self,
        note: NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Result<NoteIdentity, IdentityError> {
        self.0.mint_keyed(note, key)
    }

    /// Resolve only the compiled producer's own occurrence.
    pub fn resolve(&self, identity: NoteIdentity) -> Resolution {
        self.0.resolve(identity)
    }

    /// Release only the compiled producer's own occurrence.
    pub fn release(&mut self, identity: NoteIdentity) -> Resolution {
        self.0.release(identity)
    }

    /// How many compiled occurrences this range holds. Read at a mixed boundary.
    pub(crate) const fn live(&self) -> u32 {
        self.0.live
    }
}

impl LiveRangeMinter {
    /// Existing immutable policy authority; no additional plan cache is retained.
    #[cfg(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    ))]
    pub(crate) fn instrument_policy_plan(&self) -> Option<crate::plan::PlanId> {
        self.0.group_policy.as_ref().map(|policy| policy.plan_id())
    }

    /// Mint only inside this audio owner's live producer range.
    pub fn mint_keyed(
        &mut self,
        note: NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Result<NoteIdentity, IdentityError> {
        self.0.mint_keyed(note, key)
    }

    /// Resolve only the live producer's own occurrence.
    pub fn resolve(&self, identity: NoteIdentity) -> Resolution {
        self.0.resolve(identity)
    }

    /// Release only the live producer's own occurrence.
    pub fn release(&mut self, identity: NoteIdentity) -> Resolution {
        self.0.release(identity)
    }

    #[cfg(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    ))]
    /// Commit a release after the whole group has resolved Live under this exclusive
    /// minter. Members must be distinct and no intervening mint may reuse their slots.
    pub(crate) fn release_resolved(&mut self, identity: NoteIdentity) {
        self.0.release_resolved(identity);
    }

    /// How many live occurrences this range holds. Read when a reset retires its owner.
    #[cfg(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    ))]
    pub(crate) const fn live(&self) -> u32 {
        self.0.live
    }
}

impl IdentityTable {
    /// [`Self::mint`], recording the key the note-on named.
    pub fn mint_keyed(
        &mut self,
        producer: ProducerId,
        note: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Result<NoteIdentity, IdentityError> {
        self.mint_in_lane(producer, note, key, None)
    }

    /// Issue a fresh generation in the compiled lane named by a normalized loop pass.
    pub(crate) fn mint_in_lane(
        &mut self,
        producer: ProducerId,
        note: NoteSlot,
        key: crate::quantities::MidiNote,
        lane: Option<u16>,
    ) -> Result<NoteIdentity, IdentityError> {
        let range = *self
            .ranges
            .get(usize::from(producer.as_u16()))
            .ok_or(IdentityError::UnknownProducer { producer })?;
        let owned = range;
        let range = self
            .group_policy
            .as_ref()
            .map_or(Ok(owned), |policy| policy.note_range(producer, note))?;
        if range.start < owned.start
            || range
                .start
                .checked_add(range.len)
                .zip(owned.start.checked_add(owned.len))
                .is_none_or(|(end, owned_end)| end > owned_end)
        {
            return Err(IdentityError::GroupPolicyLayout);
        }

        let range = if let Some(lane) = lane {
            let start = u32::from(lane);
            if start < range.start || start - range.start >= range.len {
                return Err(IdentityError::GroupPolicyLayout);
            }
            Range { start, len: 1 }
        } else {
            range
        };
        for offset in 0..range.len {
            let index = range.start.saturating_add(offset);
            let Some(slot) = self.slots.get_mut(index as usize) else {
                break;
            };
            if let Slot::Free { next_generation } = *slot {
                let sequence = self.minted;
                self.minted = self.minted.saturating_add(1);
                *slot = Slot::Live {
                    generation: next_generation,
                    note,
                    key,
                    sequence,
                };
                self.live = self.live.saturating_add(1);
                return Ok(NoteIdentity {
                    table: self.id,
                    index: u16::try_from(index).unwrap_or(u16::MAX),
                    generation: next_generation,
                });
            }
        }

        // No free index. **Which condition this is matters**, and the two are not the same
        // fault: if every index is live the producer is holding more notes at once than it
        // was admitted for, which is over-emission; if some are retired, the usable range
        // shrank underneath a producer that declared correctly. Reporting the second as the
        // first would send someone to fix a producer that is behaving.
        let mut retired = 0_u32;
        for offset in 0..range.len {
            let index = range.start.saturating_add(offset);
            if matches!(self.slots.get(index as usize), Some(Slot::Retired)) {
                retired = retired.saturating_add(1);
            }
        }
        if let Some(policy) = &self.group_policy {
            return Err(policy.note_capacity_error(producer, note, retired));
        }
        let admitted = HeldNoteCount::measured(range.len);
        if retired == 0 {
            Err(IdentityError::ProducerOverEmitted { producer, admitted })
        } else {
            Err(IdentityError::ProducerRangeEroded {
                producer,
                admitted,
                retired,
            })
        }
    }

    /// The node an identity's note plays, if it names a live one.
    ///
    /// This is what lets a release carry the identity alone: the node was named at the
    /// note-on, when the occurrence was created, so nothing later has to carry it. An
    /// identity that names no live note has no node either — which is the same refusal
    /// [`Self::resolve`] gives, and not a reason to guess one.
    pub fn note_of(&self, identity: NoteIdentity) -> Option<NoteSlot> {
        if identity.table != self.id {
            return None;
        }
        match self.slots.get(usize::from(identity.index)) {
            Some(Slot::Live {
                generation, note, ..
            }) if *generation == identity.generation => Some(*note),
            _ => None,
        }
    }

    /// The key an identity's note was minted at, if it names a live one (ADR-0058).
    pub fn key_of(&self, identity: NoteIdentity) -> Option<crate::quantities::MidiNote> {
        if identity.table != self.id {
            return None;
        }
        match self.slots.get(usize::from(identity.index)) {
            Some(Slot::Live {
                generation, key, ..
            }) if *generation == identity.generation => Some(*key),
            _ => None,
        }
    }

    /// What an identity names.
    pub fn resolve(&self, identity: NoteIdentity) -> Resolution {
        if identity.table != self.id {
            return Resolution::ForeignTable {
                minted_by: identity.table,
            };
        }
        match self.slots.get(usize::from(identity.index)) {
            Some(Slot::Live { generation, .. }) if *generation == identity.generation => {
                Resolution::Live
            }
            Some(Slot::Live { .. }) => Resolution::Orphan(OrphanCause::SupersededGeneration),
            Some(Slot::Retired) => Resolution::Orphan(OrphanCause::RetiredIndex),
            Some(Slot::Free { .. }) | None => Resolution::Orphan(OrphanCause::FreeIndex),
        }
    }

    /// Whether releasing this live occurrence would retire its index.
    /// A steal must check this before ending its victim, since it needs the freed index
    /// for the replacement note in the same operation.
    pub(crate) fn release_would_retire(&self, identity: NoteIdentity) -> bool {
        self.resolve(identity) == Resolution::Live && identity.generation >= self.generation_ceiling
    }

    /// Release the note an identity names, freeing its index for reuse.
    ///
    /// Returns what the identity resolved to. Only [`Resolution::Live`] releases anything:
    /// an orphan is refused, which is ADR-0046 clause 3's "counted rather than allowed to
    /// release another note" made executable.
    ///
    /// **Advancing the generation is what makes the released identity stale**, and it is
    /// where retirement happens: an index whose generation space is spent is withdrawn
    /// instead of restarted, because reusing a generation would let a stale identity match a
    /// live note.
    pub fn release(&mut self, identity: NoteIdentity) -> Resolution {
        let resolution = self.resolve(identity);
        if resolution != Resolution::Live {
            return resolution;
        }
        let index = usize::from(identity.index);
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = if identity.generation >= self.generation_ceiling {
                self.retired = self.retired.saturating_add(1);
                Slot::Retired
            } else {
                Slot::Free {
                    next_generation: identity.generation.saturating_add(1),
                }
            };
            self.live = self.live.saturating_sub(1);
        }
        resolution
    }

    /// Release the note an identity names, **only if that identity is the producer's**.
    ///
    /// `SOUND-INV-017` gives every producer a disjoint index range, and ADR-0046 clause 6
    /// partitions hold entitlements so that "no producer borrows another's unused holds".
    /// [`Self::release`] enforces the first through the occurrence but not the second
    /// through the producer: a live source presenting a **compiled** occurrence releases a
    /// note it never opened, spends its own hold on it, and leaves its own note occupied —
    /// so its next note-on finds the range full with a hold still free, which is the
    /// identity shortage that is otherwise unreachable. An independent review found it.
    ///
    /// Refusing by range rather than by minter bookkeeping keeps the rule where the
    /// invariant puts it: the ranges are disjoint by construction, so an index names exactly
    /// one producer and no second record has to agree.
    pub fn release_for(
        &mut self,
        producer: super::ProducerId,
        identity: NoteIdentity,
    ) -> Resolution {
        let resolution = self.resolve_for(producer, identity);
        if resolution != Resolution::Live {
            return resolution;
        }
        self.release(identity)
    }

    /// Read-only preflight for an atomic group belonging to one producer.
    pub(crate) fn resolve_for(
        &self,
        producer: super::ProducerId,
        identity: NoteIdentity,
    ) -> Resolution {
        if identity.table != self.id {
            return Resolution::ForeignTable {
                minted_by: identity.table,
            };
        }
        let Some(range) = self.ranges.get(usize::from(producer.as_u16())) else {
            return Resolution::Orphan(OrphanCause::FreeIndex);
        };
        let index = u32::from(identity.index);
        if index < range.start || index >= range.start.saturating_add(range.len) {
            // Not this producer's occurrence. Reported as an orphan rather than a distinct
            // cause because that is what it is *to this producer*: an identity naming no note
            // it holds open. The caller counts it against the producer that offered it.
            return Resolution::Orphan(OrphanCause::FreeIndex);
        }
        self.resolve(identity)
    }

    /// Release every live note, as a panic, transport stop or sustain lift does.
    ///
    /// One bounded operation rather than one event per voice, per ADR-0046 clause 6. Every
    /// identity it ends becomes an orphan by the same rule an individual release uses, so a
    /// release arriving afterwards for a note this took is refused rather than double-freed.
    ///
    /// **Scoped**, because clause 6 applies the operation "to owned voices within the source
    /// event". A panic or a transport stop reaches everything; a sustain lift or a
    /// script-driven mass release reaches one producer and must not end another's notes.
    pub fn release_all(&mut self, scope: ReleaseScope) -> HeldNoteCount {
        let (first, last) = match scope {
            ReleaseScope::Everything => (0_usize, self.slots.len()),
            ReleaseScope::Producer(producer) => {
                let Some(range) = self.ranges.get(usize::from(producer.as_u16())) else {
                    return HeldNoteCount::NONE;
                };
                let start = range.start as usize;
                (start, start.saturating_add(range.len as usize))
            }
        };
        let mut ended = 0;
        for index in first..last {
            let Some(slot) = self.slots.get_mut(index) else {
                break;
            };
            if let Slot::Live { generation, .. } = *slot {
                *slot = if generation >= self.generation_ceiling {
                    self.retired = self.retired.saturating_add(1);
                    Slot::Retired
                } else {
                    Slot::Free {
                        next_generation: generation.saturating_add(1),
                    }
                };
                ended += 1;
            }
        }
        self.live = self.live.saturating_sub(ended);
        HeldNoteCount::measured(ended)
    }
}

impl LiveNotes {
    /// At most the admitted identity partition is inspected; no table is mutated.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn has_live(&self) -> bool {
        for slot in &self.slots {
            if slot.is_some() {
                return true;
            }
        }
        false
    }

    /// Compiled-session readmission may retire only this explicitly declared range.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn has_live_outside(&self, producer: ProducerId) -> bool {
        let Some(range) = self.ranges.get(usize::from(producer.as_u16())) else {
            return self.has_live();
        };
        let first = range.start as usize;
        let Some(last) = first.checked_add(range.len as usize) else {
            return true;
        };
        if last > self.slots.len() {
            return true;
        }
        for (index, note) in self.slots.iter().enumerate() {
            if note.is_some() && !(first..last).contains(&index) {
                return true;
            }
        }
        false
    }

    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn live_count(&self) -> HeldNoteCount {
        let mut count = 0_u32;
        for note in &self.slots {
            if note.is_some() {
                count = count.saturating_add(1);
            }
        }
        HeldNoteCount::measured(count)
    }

    /// Which table's occurrences this registry accepts.
    pub const fn id(&self) -> super::TableId {
        self.id
    }

    /// Record that an occurrence is now sounding on `note`.
    ///
    /// The node comes from the **on edge**, not from the minting table: the renderer applies
    /// an event stream, and what that stream says is played is what it plays. An index the
    /// minter has since reissued therefore reads correctly here, because this is written in
    /// the order the events are applied rather than in the order they were stamped.
    ///
    /// Silently overwrites a slot already holding an older generation. That is the reissued
    /// index, and it is the intended case: the older occurrence's release, if one is still in
    /// flight, then resolves as an orphan, which is what it is.
    pub fn admit(
        &mut self,
        identity: NoteIdentity,
        note: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) {
        if identity.table != self.id {
            return;
        }
        if let Some(slot) = self.slots.get_mut(usize::from(identity.index)) {
            *slot = Some(LiveNote {
                generation: identity.generation,
                note,
                key,
            });
        }
    }

    /// The node and key an occurrence is sounding on, if it names a live one.
    pub fn note_and_key(
        &self,
        identity: NoteIdentity,
    ) -> Option<(crate::plan::NoteSlot, crate::quantities::MidiNote)> {
        if identity.table != self.id {
            return None;
        }
        match self.slots.get(usize::from(identity.index)) {
            Some(Some(live)) if live.generation == identity.generation => {
                Some((live.note, live.key))
            }
            _ => None,
        }
    }

    /// The node an occurrence is sounding on, if it names a live one.
    pub fn note_of(&self, identity: NoteIdentity) -> Option<crate::plan::NoteSlot> {
        if identity.table != self.id {
            return None;
        }
        match self.slots.get(usize::from(identity.index)) {
            Some(Some(live)) if live.generation == identity.generation => Some(live.note),
            _ => None,
        }
    }

    /// End the note an occurrence names, and say what it was.
    ///
    /// Only a live occurrence clears anything: an orphan is refused, which is ADR-0046
    /// clause 3's "counted rather than allowed to release another note" made executable at
    /// the point the release is applied.
    pub fn release(&mut self, identity: NoteIdentity) -> Option<crate::plan::NoteSlot> {
        let note = self.note_of(identity)?;
        if let Some(slot) = self.slots.get_mut(usize::from(identity.index)) {
            *slot = None;
        }
        Some(note)
    }

    /// Snapshot one producer's sounding notes into caller-owned storage before a mixed
    /// boundary release mutates the registry. `None` means the producer is absent or the
    /// buffer is shorter than its admitted span; neither case changes the registry.
    #[allow(dead_code)] // The mixed adoption owner is not connected yet.
    pub(crate) fn preview_producer(
        &self,
        producer: super::ProducerId,
        ended: &mut [Option<super::EndedNote>],
    ) -> Option<HeldNoteCount> {
        let range = self.ranges.get(usize::from(producer.as_u16()))?;
        let first = range.start as usize;
        let last = first.checked_add(range.len as usize)?;
        if ended.len() < last.saturating_sub(first)
            || last > usize::from(u16::MAX).saturating_add(1)
        {
            return None;
        }
        let mut count = 0_u32;
        for index in first..last {
            let Some(Some(live)) = self.slots.get(index) else {
                continue;
            };
            let out = ended.get_mut(count as usize)?;
            // The checked span ends inside the u16 identity index space.
            #[allow(clippy::cast_possible_truncation)]
            let index = index as u16;
            *out = Some(super::EndedNote {
                identity: super::NoteIdentity {
                    table: self.id,
                    index,
                    generation: live.generation,
                },
                note: live.note,
                index,
            });
            count = count.saturating_add(1);
        }
        Some(HeldNoteCount::measured(count))
    }

    /// End every note in `scope`, writing each one's node into `ended`.
    ///
    /// The registry half of ADR-0046 clause 6's bounded mass release, and the half
    /// [ADR-0050](../../../plans/v2/decisions/ADR-0050-transport-activation.md) clause 5
    /// puts on the audio thread. The allocator half is the control's and runs elsewhere,
    /// against a different set: this clears what is **sounding**, while the table releases
    /// what a retired schedule still **reserves**, and ADR-0050 clause 3 is explicit that
    /// those two sets overlap without containing each other.
    ///
    /// Returns how many notes it ended, and writes their nodes into `ended` so the caller can
    /// lower those gates without a second walk. `ended` is filled by index into storage the
    /// caller already owns and is never grown.
    ///
    /// **All or nothing.** A buffer too short to name the scope ends **nothing** and returns
    /// zero. Clearing what it cannot name would strand those notes: their registry entries
    /// would be gone, so no later release could reach them and no caller could learn which
    /// gates were left raised — a note sounding forever with nothing able to end it. An
    /// independent review found the first version doing exactly that. Refusing leaves every
    /// note where it was, which a conforming caller can retry and a non-conforming one can
    /// at least detect.
    ///
    /// The bound is the **scope's span**, not its live count, because that is what a caller
    /// can size against a declaration: a producer's span is its admitted
    /// `simultaneous_notes`, known at admission and preallocated. So the refusal branch is
    /// unreachable for a conforming caller and exists to make the failure safe rather than
    /// to be relied on.
    pub fn release_all(
        &mut self,
        scope: ReleaseScope,
        ended: &mut [Option<super::EndedNote>],
    ) -> HeldNoteCount {
        let (first, last) = match scope {
            ReleaseScope::Everything => (0_usize, self.slots.len()),
            ReleaseScope::Producer(producer) => {
                let Some(range) = self.ranges.get(usize::from(producer.as_u16())) else {
                    return HeldNoteCount::NONE;
                };
                let start = range.start as usize;
                (start, start.saturating_add(range.len as usize))
            }
        };
        if ended.len() < last.saturating_sub(first)
            || last > usize::from(u16::MAX).saturating_add(1)
        {
            return HeldNoteCount::NONE;
        }
        let mut count = 0_u32;
        for index in first..last {
            let Some(slot) = self.slots.get_mut(index) else {
                break;
            };
            let Some(live) = slot.take() else {
                continue;
            };
            if let Some(out) = ended.get_mut(count as usize) {
                // The checked span ends inside the u16 identity index space.
                #[allow(clippy::cast_possible_truncation)]
                let index = index as u16;
                *out = Some(super::EndedNote {
                    identity: super::NoteIdentity {
                        table: self.id,
                        index,
                        generation: live.generation,
                    },
                    note: live.note,
                    index,
                });
            }
            count = count.saturating_add(1);
        }
        HeldNoteCount::measured(count)
    }
}

impl IdentityTable {
    /// The note a producer's full range would give up under a stealing policy (ADR-0058):
    /// its oldest live note, or under `SameNote` the newest live note on `note` at `key` if
    /// there is one. `None` where the range holds no live note or the policy refuses.
    ///
    /// A bounded predicate over prepared slots; construction stays off-thread.
    pub fn victim(
        &self,
        producer: ProducerId,
        policy: crate::ir::StealingPolicy,
        note: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
        eligible: &impl Fn(u16) -> bool,
    ) -> Option<NoteIdentity> {
        if !policy.steals() {
            return None;
        }
        let range = self.range_for_note(producer, note)?;
        let start = usize::try_from(range.start).ok()?;
        let slots = self
            .slots
            .get(start..start.checked_add(usize::try_from(range.len).ok()?)?)?;
        select_victim(self.id, range.start, slots, policy, note, key, eligible)
    }

    fn range_for_note(&self, producer: ProducerId, note: NoteSlot) -> Option<Range> {
        match &self.group_policy {
            Some(policy) => policy.note_range(producer, note).ok(),
            None => self.ranges.get(usize::from(producer.as_u16())).copied(),
        }
    }

    pub(crate) fn note_grant_full(&self, producer: ProducerId, note: NoteSlot) -> bool {
        self.range_for_note(producer, note).is_some_and(|range| {
            (0..range.len).all(|offset| {
                matches!(
                    self.slots.get(range.start.saturating_add(offset) as usize),
                    Some(Slot::Live { .. })
                )
            })
        })
    }

    /// Whether every index in the producer's range is live: the condition under which a
    /// note-on steals rather than mints (ADR-0058), asked before a hold is spent on it.
    pub fn is_full(&self, producer: ProducerId) -> bool {
        let Some(range) = self.ranges.get(usize::from(producer.as_u16())) else {
            return false;
        };
        (0..range.len).all(|offset| {
            matches!(
                self.slots.get(range.start.saturating_add(offset) as usize),
                Some(Slot::Live { .. })
            )
        })
    }
}

#[cfg(feature = "simulated-ingress")]
impl LiveNotes {
    pub(crate) fn can_continue_notes(
        &self,
        bindings: &crate::plan::note_binding::NoteBindings,
    ) -> bool {
        // Exhaustive: only `slots` names a plan; IDs and producer ranges are plan-free.
        let Self {
            id: _,
            slots: _,
            ranges: _,
        } = self;
        for entry in &self.slots {
            if let Some(note) = entry
                && !bindings.accepts_note(note.note)
            {
                return false;
            }
        }
        true
    }

    /// Registry entries one continuation binding pass visits; fixed at preparation.
    #[cfg(feature = "mixed-transfer-rehearsal")]
    pub(crate) fn binding_extent(&self) -> usize {
        self.slots.len()
    }

    /// Actual identities and pool indices stay in place; only target bindings change.
    pub(crate) fn continue_note_bindings(
        &mut self,
        bindings: &crate::plan::note_binding::NoteBindings,
    ) {
        for note in self.slots.iter_mut().flatten() {
            bindings.apply_note(&mut note.note);
        }
    }
}

#[cfg(feature = "mixed-transfer-rehearsal")]
impl RangeMinter {
    pub(crate) fn accepts_plan_bindings<B: crate::plan::binding::ProspectiveBindings>(
        &self,
        bindings: B,
    ) -> bool {
        // Exhaustive: only a live slot's note names a plan. Generations, counts and the
        // range are the actual authority and are never rebuilt.
        let Self {
            group_policy: _,
            id: _,
            producer: _,
            span: _,
            slots: _,
            generation_ceiling: _,
            retired: _,
            live: _,
            minted: _,
        } = self;
        if self.group_policy.is_some() {
            return false;
        }
        for slot in &self.slots {
            if let Slot::Live { note, .. } = slot
                && !bindings.accepts_note(*note)
            {
                return false;
            }
        }
        true
    }

    /// Minter slots one continuation binding pass visits; fixed at arm.
    pub(crate) fn binding_extent(&self) -> usize {
        self.slots.len()
    }

    /// Every live slot was checked before mutation; authority and generations stay.
    pub(crate) fn apply_plan_bindings<B: crate::plan::binding::ProspectiveBindings>(
        &mut self,
        bindings: B,
    ) {
        for slot in &mut self.slots {
            if let Slot::Live { note, .. } = slot {
                *note = bindings.note(*note);
            }
        }
    }
}

impl LiveNotes {
    /// The registry's own admitted span for a producer, read during
    /// boundary preflight and bounded audio-thread cuts rather than inferred from another partition.
    pub(crate) fn producer_range(&self, producer: ProducerId) -> Option<Range> {
        self.ranges.get(usize::from(producer.as_u16())).copied()
    }
}

fn select_victim(
    table: super::TableId,
    start: u32,
    slots: &[Slot],
    policy: crate::ir::StealingPolicy,
    note: NoteSlot,
    key: crate::quantities::MidiNote,
    eligible: &impl Fn(u16) -> bool,
) -> Option<NoteIdentity> {
    let mut oldest: Option<(u64, NoteIdentity)> = None;
    let mut same: Option<(u64, NoteIdentity)> = None;
    for (offset, candidate) in slots.iter().enumerate() {
        let index = start.checked_add(u32::try_from(offset).ok()?)?;
        let Slot::Live {
            generation,
            note: held,
            key: held_key,
            sequence,
        } = candidate
        else {
            continue;
        };
        let index = u16::try_from(index).unwrap_or(u16::MAX);
        if !eligible(index) {
            continue;
        }
        let identity = NoteIdentity {
            table,
            index,
            generation: *generation,
        };
        if oldest.is_none_or(|(age, _)| *sequence < age) {
            oldest = Some((*sequence, identity));
        }
        if *held == note && *held_key == key && same.is_none_or(|(age, _)| *sequence > age) {
            same = Some((*sequence, identity));
        }
    }
    match policy {
        crate::ir::StealingPolicy::SameNote { .. } => same.or(oldest),
        crate::ir::StealingPolicy::Oldest { .. } | crate::ir::StealingPolicy::None => oldest,
    }
    .map(|(_, identity)| identity)
}

#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
impl LiveRangeMinter {
    pub(crate) fn replace_phrase(
        &mut self,
        old: NoteIdentity,
        target: NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Option<NoteIdentity> {
        if old.table != self.0.id || old.generation >= self.0.generation_ceiling {
            return None;
        }
        let offset = usize::try_from(u32::from(old.index).checked_sub(self.0.span.start)?).ok()?;
        let Slot::Live {
            generation,
            note,
            key: held,
            sequence,
        } = self.0.slots.get_mut(offset)?
        else {
            return None;
        };
        if *generation != old.generation || *note != target {
            return None;
        }
        *generation = generation.checked_add(1)?;
        *held = key;
        *sequence = self.0.minted;
        self.0.minted = self.0.minted.saturating_add(1);
        Some(NoteIdentity {
            generation: *generation,
            ..old
        })
    }

    pub(crate) fn steal_candidate(
        &self,
        policy: crate::ir::StealingPolicy,
        note: NoteSlot,
        key: crate::quantities::MidiNote,
        eligible: &impl Fn(u16) -> bool,
    ) -> Option<(NoteIdentity, bool)> {
        if !policy.steals() {
            return None;
        }
        let range = match &self.0.group_policy {
            Some(groups) => groups.note_range(self.0.producer, note).ok()?,
            None => self.0.span,
        };
        let start = usize::try_from(range.start.checked_sub(self.0.span.start)?).ok()?;
        let slots = self
            .0
            .slots
            .get(start..start.checked_add(usize::try_from(range.len).ok()?)?)?;
        if slots.iter().any(|slot| !matches!(slot, Slot::Live { .. })) {
            return None;
        }
        let victim = select_victim(self.0.id, range.start, slots, policy, note, key, eligible)?;
        let offset =
            usize::try_from(u32::from(victim.index).checked_sub(self.0.span.start)?).ok()?;
        let Slot::Live {
            note: old,
            key: old_key,
            ..
        } = self.0.slots.get(offset)?
        else {
            return None;
        };
        (victim.generation < self.0.generation_ceiling).then_some((
            victim,
            matches!(policy, crate::ir::StealingPolicy::SameNote { .. })
                && *old == note
                && *old_key == key,
        ))
    }
}
