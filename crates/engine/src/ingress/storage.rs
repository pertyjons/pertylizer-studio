//! Registered ingress arrays. Owner headers and preexisting plan/renderer are separate.
use super::{IngressEntry, IngressPrepareError, PendingStart, PerformanceIngress};
use crate::{
    compile::storage::{
        PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
    },
    identity::{NoteIdentity, ProducerId},
    quantities::{EventCount, HeldNoteCount, PreparedBytes},
    render::TimedEvent,
};
pub(super) const STORAGE: StorageContext = StorageContext::new(PreparationStage::Ingress);

/// Pure backing quote for the five registered ingress arrays. This does not
/// grant producer ownership or validate renderer, release-share or mixed admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IngressStorageQuote {
    pub(super) depth: PreparationEntries,
    partition: PreparationEntries,
    holds: PreparationEntries,
    transferred: PreparationEntries,
    backing: PreparedBytes,
    total: PreparedBytes,
}
impl IngressStorageQuote {
    pub fn for_plan(
        profile: &crate::profile::HostProfile,
        plan: &crate::plan::CompiledPlan,
        producer: ProducerId,
    ) -> Result<Self, IngressPrepareError> {
        let holds = plan
            .note_producer_holds()
            .get(usize::from(producer.as_u16()))
            .copied()
            .ok_or(IngressPrepareError::UnknownProducer { producer })?;
        Ok(Self::for_ranges(
            profile
                .limits()
                .events()
                .queues()
                .performance_ingress_capacity(),
            plan.note_producer_ranges(),
            holds,
        )?)
    }
    /// Static pre-owner counts. No allocation, store ID or note identity is issued.
    pub fn for_ranges(
        depth: EventCount,
        ranges: &[HeldNoteCount],
        holds: EventCount,
    ) -> Result<Self, PreparationStorageError> {
        let layout = || PreparationStorageError::Layout {
            stage: PreparationStage::Ingress,
        };
        let partition = ranges.iter().try_fold(0_u64, |n, r| {
            n.checked_add(u64::from(r.get())).ok_or_else(layout)
        })?;
        Self::for_counts(
            PreparationEntries::new(depth.as_usize().ok_or_else(layout)?),
            PreparationEntries::new(usize::try_from(partition).map_err(|_| layout())?),
            PreparationEntries::new(holds.as_usize().ok_or_else(layout)?),
        )
    }
    pub(super) fn for_counts(
        depth: PreparationEntries,
        partition: PreparationEntries,
        holds: PreparationEntries,
    ) -> Result<Self, PreparationStorageError> {
        let transferred = PreparationEntries::new(partition.get().checked_mul(4).ok_or(
            PreparationStorageError::Layout {
                stage: PreparationStage::Ingress,
            },
        )?);
        let mut backing = PreparedBytes::NONE;
        for term in [
            STORAGE.bytes::<Option<IngressEntry>>(depth.get())?,
            STORAGE.bytes::<Option<PendingStart>>(partition.get())?,
            STORAGE.bytes::<Option<TimedEvent>>(depth.get())?,
            STORAGE.bytes::<Option<NoteIdentity>>(holds.get())?,
            STORAGE.bytes::<Option<NoteIdentity>>(transferred.get())?,
        ] {
            backing = STORAGE.add(backing, term)?;
        }
        Ok(Self {
            depth,
            partition,
            holds,
            transferred,
            backing,
            total: STORAGE.add(backing, STORAGE.bytes::<PerformanceIngress>(1)?)?,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.backing
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.backing
    }
    /// The inline store and its five arrays, excluding its enclosing owner's header.
    pub const fn retained_storage_bound(self) -> PreparedBytes {
        self.total
    }

    #[cfg(feature = "simulated-ingress")]
    pub(super) fn prepare(self) -> Result<Buffers, PreparationStorageError> {
        Ok(Buffers {
            entries: STORAGE.filled(self.depth.get(), None, "ingress entries")?,
            pending: STORAGE.filled(self.partition.get(), None, "ingress pending starts")?,
            expressions: STORAGE.filled(self.depth.get(), None, "ingress delayed expressions")?,
            held: STORAGE.filled(self.holds.get(), None, "ingress stolen holds")?,
            transferred: STORAGE.filled(
                self.transferred.get(),
                None,
                "ingress transferred releases",
            )?,
        })
    }
}
#[cfg(feature = "simulated-ingress")]
pub(super) struct Buffers {
    pub(super) entries: Vec<Option<IngressEntry>>,
    pub(super) pending: Vec<Option<PendingStart>>,
    pub(super) expressions: Vec<Option<TimedEvent>>,
    pub(super) held: Vec<Option<NoteIdentity>>,
    pub(super) transferred: Vec<Option<NoteIdentity>>,
}
impl PerformanceIngress {
    /// Actual vector capacities, excluding the inline store and enclosing owners.
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        let mut bytes = PreparedBytes::NONE;
        for term in [
            STORAGE.bytes::<Option<IngressEntry>>(self.entries.capacity())?,
            STORAGE.bytes::<Option<PendingStart>>(self.pending.capacity())?,
            STORAGE.bytes::<Option<TimedEvent>>(self.delayed_expressions.capacity())?,
            STORAGE.bytes::<Option<NoteIdentity>>(self.stolen_with_hold.capacity())?,
            STORAGE.bytes::<Option<NoteIdentity>>(self.stolen_transferred.capacity())?,
        ] {
            bytes = STORAGE.add(bytes, term)?;
        }
        Ok(bytes)
    }
}
