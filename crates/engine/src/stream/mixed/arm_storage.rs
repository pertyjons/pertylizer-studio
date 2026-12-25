//! First-arm backing. Inline enclosing owners and later lifecycle owners are separate.
use super::*;
use crate::{
    compile::storage::{
        PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
    },
    quantities::PreparedBytes,
};
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
use std::{alloc::Layout, sync::atomic::AtomicUsize};
pub(super) const STORAGE: StorageContext = StorageContext::new(PreparationStage::MixedArm);
fn layout_error() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::MixedArm,
    }
}
fn schedule_error(error: crate::schedule::ScheduleStorageError) -> PreparationStorageError {
    match error {
        crate::schedule::ScheduleStorageError::Layout => layout_error(),
        crate::schedule::ScheduleStorageError::Allocation(role) => {
            PreparationStorageError::Allocation {
                stage: PreparationStage::MixedArm,
                role,
            }
        }
        crate::schedule::ScheduleStorageError::Capacity(role) => STORAGE.capacity(role),
    }
}
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
pub(super) fn shared_body<T>() -> Result<PreparedBytes, PreparationStorageError> {
    let body = Layout::new::<[AtomicUsize; 2]>()
        .extend(Layout::new::<T>())
        .map_err(|_| layout_error())?
        .0
        .pad_to_align();
    Ok(PreparedBytes::measured(
        u64::try_from(body.size()).map_err(|_| layout_error())?,
    ))
}
#[cfg(all(test, feature = "simulated-ingress"))]
fn ring_view<T>(places: usize) -> Result<PreparedBytes, PreparationStorageError> {
    let _ = places.checked_mul(2).ok_or_else(layout_error)?;
    STORAGE.add(shared_body::<HeapRb<T>>()?, STORAGE.bytes::<T>(places)?)
}
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
fn scalar_shared_views() -> Result<PreparedBytes, PreparationStorageError> {
    STORAGE.add(
        STORAGE.add(shared_body::<AtomicUsize>()?, shared_body::<AtomicBool>()?)?,
        shared_body::<AtomicU64>()?,
    )
}
#[cfg(all(test, feature = "simulated-ingress"))]
fn embedded_ring_views(places: usize) -> Result<PreparedBytes, PreparationStorageError> {
    STORAGE.add(
        ring_view::<MixedIngressCommand>(places)?,
        ring_view::<MixedIngressResult>(places)?,
    )
}

/// Backing of the first one-shot arm, with an input-inclusive conservative ceiling.
/// Every new shared view pays its full backing. A host transfer must also add
/// `MixedTransferArmed::initial_shared_view_backing_bound` (two activation-counter
/// views and one boundary-clock view), its host queues, inline wrappers and refusal
/// carriers. Later activation, reset and retirement owners are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedArmStorageQuote {
    pub(super) local: LocalQuote,
    construction_new: PreparedBytes,
    retained_new: PreparedBytes,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl MixedArmStorageQuote {
    /// Pure sizing of additional arm backing in this build configuration. Existing
    /// plan, stream and candidate input owners are separate charges. Scope entries
    /// are actual control/audio bend capacities; this grants no runtime admission.
    pub fn for_producers(
        profile: &HostProfile,
        compiled: HeldNoteCount,
        live: HeldNoteCount,
        holds: EventCount,
        control_bend_entries: PreparationEntries,
        audio_bend_entries: PreparationEntries,
    ) -> Result<Self, CompileError> {
        let compiled_entries =
            PreparationEntries::new(usize::try_from(compiled.get()).map_err(|_| layout_error())?);
        let local = LocalQuote::for_shape(profile, compiled_entries, control_bend_entries)?;
        let mut retained_new =
            STORAGE.add(local.backing, STORAGE.bytes::<MixedAudioCandidate>(1)?)?;
        retained_new = STORAGE.add(
            retained_new,
            PublicationArbiter::preparation_one_quantum_backing_bound(profile)?,
        )?;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        {
            let depth = profile
                .limits()
                .events()
                .queues()
                .performance_ingress_capacity();
            let q = depth.as_usize().ok_or_else(layout_error)?;
            let h = holds.as_usize().ok_or_else(layout_error)?;
            let width =
                MixedIngressQueueCount::capacity(q.checked_add(h).ok_or_else(layout_error)?)
                    .ok_or_else(layout_error)?;
            let queue = MixedIngressQueueCount::capacity(q).ok_or_else(layout_error)?;
            let occurrence = occurrence::MixedOccurrenceStorageQuote::for_shape(
                width,
                queue,
                MixedBendScopeCapacity(audio_bend_entries.get()),
            )?;
            retained_new = STORAGE.add(retained_new, occurrence.retained_backing_bound())?;
            retained_new = STORAGE.add(
                retained_new,
                crate::ingress::IngressStorageQuote::for_ranges(depth, &[compiled, live], holds)?
                    .retained_backing_bound(),
            )?;
            // Both halves keep one view of each body, including during first arm.
            for _ in 0..2 {
                retained_new = STORAGE.add(retained_new, scalar_shared_views()?)?;
            }
            #[cfg(all(test, feature = "simulated-ingress"))]
            for _ in 0..2 {
                retained_new =
                    STORAGE.add(retained_new, embedded_ring_views(local.journal.get())?)?;
            }
        }
        #[cfg(not(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        )))]
        let _ = (live, holds, audio_bend_entries);
        // Conservative sum: temporary refusal boxes and the successful capsule need
        // not coexist. Earlier arm locals can coexist with a refusal box.
        let construction_new = STORAGE.add(
            STORAGE.add(retained_new, STORAGE.bytes::<MixedOneShotArmRefusal>(1)?)?,
            STORAGE.bytes::<(MixedCapsulePrepareError, MixedStampedCandidate)>(1)?,
        )?;
        Ok(Self {
            local,
            construction_new,
            retained_new,
            construction: construction_new,
            retained: retained_new,
        })
    }
    /// Includes both complete input backings as a conservative ceiling: old history
    /// and token buffers that disappear at commit are deliberately not discounted.
    pub fn for_prepared(
        owner: &MixedJoinedPrepared,
        candidate: &MixedStampedCandidate,
        profile: &HostProfile,
    ) -> Result<Self, CompileError> {
        Self::for_prepared_with_tables(
            owner,
            candidate,
            profile,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
            None,
        )
    }
    pub(super) fn for_prepared_with_tables(
        owner: &MixedJoinedPrepared,
        candidate: &MixedStampedCandidate,
        profile: &HostProfile,
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        tables: Option<MixedBendTables>,
    ) -> Result<Self, CompileError> {
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        let (control_entries, audio_entries) = {
            let q = MixedIngressQueueCount::capacity(
                profile
                    .limits()
                    .events()
                    .queues()
                    .performance_ingress_capacity()
                    .as_usize()
                    .ok_or_else(layout_error)?,
            )
            .ok_or_else(layout_error)?;
            let tables = tables.unwrap_or_else(|| MixedBendTables::for_capacity(q));
            (
                PreparationEntries::new(tables.control.as_usize()),
                PreparationEntries::new(tables.audio.as_usize()),
            )
        };
        #[cfg(not(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        )))]
        let (control_entries, audio_entries) =
            (PreparationEntries::new(0), PreparationEntries::new(0));
        let holds = owner
            .owner
            .control
            .plan
            .note_producer_holds()
            .get(usize::from(
                owner.owner.audio.live_minter.producer().as_u16(),
            ))
            .copied()
            .unwrap_or(EventCount::NONE);
        let mut quote = Self::for_producers(
            profile,
            HeldNoteCount::measured(owner.owner.control.compiled_span.len),
            HeldNoteCount::measured(owner.owner.audio.live_minter.span().len),
            holds,
            control_entries,
            audio_entries,
        )?;
        let inputs = STORAGE.add(
            owner.retained_backing_bytes()?,
            candidate.retained_backing_bytes().map_err(schedule_error)?,
        )?;
        quote.construction = STORAGE.add(inputs, quote.construction_new)?;
        quote.retained = STORAGE.add(inputs, quote.retained_new)?;
        Ok(quote)
    }
    pub const fn construction_additional_backing_bound(self) -> PreparedBytes {
        self.construction_new
    }
    pub const fn retained_additional_backing_bound(self) -> PreparedBytes {
        self.retained_new
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LocalQuote {
    stop: PreparationEntries,
    #[cfg(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    ))]
    bends: PreparationEntries,
    #[cfg(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    ))]
    journal: PreparationEntries,
    #[cfg(all(test, feature = "simulated-ingress"))]
    inflight: PreparationEntries,
    backing: PreparedBytes,
}
impl LocalQuote {
    fn for_shape(
        profile: &HostProfile,
        stop: PreparationEntries,
        bends: PreparationEntries,
    ) -> Result<Self, CompileError> {
        let backing = STORAGE.bytes::<Option<crate::identity::EndedNote>>(stop.get())?;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        let mut backing = backing;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        let journal = {
            let q = profile
                .limits()
                .events()
                .queues()
                .performance_ingress_capacity()
                .as_usize()
                .ok_or_else(layout_error)?;
            let places = PreparationEntries::new(q.checked_add(1).ok_or_else(layout_error)?);
            backing = STORAGE.add(
                backing,
                STORAGE.bytes::<Option<MixedBendScopeCell>>(bends.get())?,
            )?;
            backing = STORAGE.add(
                backing,
                STORAGE.bytes::<MixedIngressJournalEntry>(places.get())?,
            )?;
            places
        };
        #[cfg(all(test, feature = "simulated-ingress"))]
        let inflight = {
            let quanta = profile
                .capabilities()
                .max_quanta_per_callback()?
                .as_usize()
                .ok_or_else(layout_error)?;
            let q = profile
                .limits()
                .events()
                .queues()
                .performance_ingress_capacity()
                .as_usize()
                .ok_or_else(layout_error)?;
            let entries = PreparationEntries::new(
                q.checked_mul(quanta.checked_add(1).ok_or_else(layout_error)?)
                    .ok_or_else(layout_error)?,
            );
            backing = STORAGE.add(
                backing,
                STORAGE.bytes::<Option<(TimedEvent, bool)>>(entries.get())?,
            )?;
            entries
        };
        #[cfg(not(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        )))]
        let _ = (profile, bends);
        Ok(Self {
            stop,
            backing,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
            bends,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
            journal,
            #[cfg(all(test, feature = "simulated-ingress"))]
            inflight,
        })
    }
    pub(super) fn prepare(self) -> Result<LocalBuffers, PreparationStorageError> {
        let buffers = LocalBuffers {
            stop: STORAGE.filled(self.stop.get(), None, "mixed Stop ended notes")?,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
            bends: STORAGE.filled(self.bends.get(), None, "mixed control bend scopes")?,
            #[cfg(any(
                all(test, feature = "simulated-ingress"),
                feature = "mixed-transfer-rehearsal"
            ))]
            journal: VecDeque::from(STORAGE.reserve(self.journal.get(), "mixed ingress journal")?),
            #[cfg(all(test, feature = "simulated-ingress"))]
            inflight: STORAGE.filled(self.inflight.get(), None, "mixed in-flight journal")?,
        };
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        if buffers.journal.capacity() != self.journal.get() {
            return Err(STORAGE.capacity("mixed ingress journal"));
        }
        if buffers.retained_backing_bytes()? > self.backing {
            return Err(STORAGE.capacity("mixed arm local backing"));
        }
        Ok(buffers)
    }
}
pub(super) struct LocalBuffers {
    pub stop: Vec<Option<crate::identity::EndedNote>>,
    #[cfg(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    ))]
    pub bends: Vec<Option<MixedBendScopeCell>>,
    #[cfg(any(
        all(test, feature = "simulated-ingress"),
        feature = "mixed-transfer-rehearsal"
    ))]
    pub journal: VecDeque<MixedIngressJournalEntry>,
    #[cfg(all(test, feature = "simulated-ingress"))]
    pub inflight: Vec<Option<(TimedEvent, bool)>>,
}

impl LocalBuffers {
    fn retained_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        let bytes = STORAGE.bytes::<Option<crate::identity::EndedNote>>(self.stop.capacity())?;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        let mut bytes = STORAGE.add(
            bytes,
            STORAGE.bytes::<Option<MixedBendScopeCell>>(self.bends.capacity())?,
        )?;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        {
            bytes = STORAGE.add(
                bytes,
                STORAGE.bytes::<MixedIngressJournalEntry>(self.journal.capacity())?,
            )?;
        }
        #[cfg(all(test, feature = "simulated-ingress"))]
        {
            bytes = STORAGE.add(
                bytes,
                STORAGE.bytes::<Option<(TimedEvent, bool)>>(self.inflight.capacity())?,
            )?;
        }
        Ok(bytes)
    }
}

#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
impl MixedOneShotControl {
    pub(super) fn initial_retained_backing_bytes(&self) -> Result<PreparedBytes, CompileError> {
        let mut bytes = self.control.retained_backing_bytes()?;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        {
            bytes = STORAGE.add(bytes, self.occurrence_ledger.retained_backing_bytes()?)?;
            bytes = STORAGE.add(bytes, self.pedal_ledger.retained_backing_bytes()?)?;
            bytes = STORAGE.add(
                bytes,
                STORAGE.bytes::<Option<MixedBendScopeCell>>(self.bend_scopes.capacity())?,
            )?;
            bytes = STORAGE.add(
                bytes,
                STORAGE.bytes::<MixedIngressJournalEntry>(self.ingress_journal.capacity())?,
            )?;
            bytes = STORAGE.add(bytes, scalar_shared_views()?)?;
            #[cfg(all(test, feature = "simulated-ingress"))]
            {
                use ringbuf::traits::Observer;
                bytes = STORAGE.add(
                    bytes,
                    ring_view::<MixedIngressCommand>(self.ingress_commands.0.capacity().get())?,
                )?;
                bytes = STORAGE.add(
                    bytes,
                    ring_view::<MixedIngressResult>(self.ingress_results.0.capacity().get())?,
                )?;
            }
        }
        Ok(bytes)
    }
}
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
impl MixedOneShotAudio {
    pub(super) fn initial_retained_backing_bytes(&self) -> Result<PreparedBytes, CompileError> {
        if self.render_started
            || !matches!(self.offer_slot, MixedOfferSlot::Empty)
            || self.loop_program.is_some()
        {
            return Err(STORAGE.capacity("mixed initial audio observation").into());
        }
        #[cfg(feature = "mixed-transfer-rehearsal")]
        if self.continuation.is_some() || self.reset_seal.is_some() {
            return Err(STORAGE.capacity("mixed later audio ownership").into());
        }
        let mut bytes = self.audio.retained_backing_bytes()?;
        #[cfg(feature = "mixed-transfer-rehearsal")]
        if self.activation_custody.is_some() {
            bytes = STORAGE.add(bytes, shared_body::<AtomicUsize>()?)?;
        }
        bytes = STORAGE.add(
            bytes,
            STORAGE.bytes::<MixedCompiledEvent>(self.events.capacity())?,
        )?;
        bytes = STORAGE.add(bytes, STORAGE.bytes::<MixedAudioCandidate>(1)?)?;
        bytes = STORAGE.add(
            bytes,
            STORAGE.bytes::<MixedCompiledEvent>(self.capsule.events.capacity())?,
        )?;
        bytes = STORAGE.add(
            bytes,
            STORAGE.bytes::<Option<crate::identity::EndedNote>>(self.stop_ended.capacity())?,
        )?;
        bytes = STORAGE.add(
            bytes,
            self.arbiter
                .retained_backing_bytes()
                .map_err(schedule_error)?,
        )?;
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        {
            bytes = STORAGE.add(bytes, self.test_ingress.retained_backing_bytes()?)?;
            bytes = STORAGE.add(bytes, self.occurrences.retained_backing_bytes()?)?;
            bytes = STORAGE.add(bytes, scalar_shared_views()?)?;
            #[cfg(all(test, feature = "simulated-ingress"))]
            {
                use ringbuf::traits::Observer;
                bytes = STORAGE.add(
                    bytes,
                    STORAGE.bytes::<Option<(TimedEvent, bool)>>(
                        self.test_ingress_inflight.capacity(),
                    )?,
                )?;
                bytes = STORAGE.add(
                    bytes,
                    ring_view::<MixedIngressCommand>(self.ingress_commands.0.capacity().get())?,
                )?;
                bytes = STORAGE.add(
                    bytes,
                    ring_view::<MixedIngressResult>(self.ingress_results.0.capacity().get())?,
                )?;
            }
        }
        Ok(bytes)
    }
}

#[cfg(all(test, feature = "simulated-ingress"))]
mod tests;
