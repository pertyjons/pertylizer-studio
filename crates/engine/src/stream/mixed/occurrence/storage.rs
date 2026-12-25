//! Six fixed occurrence arrays; enclosing owners and shared credit views are separate.
use super::*;
use crate::{
    compile::storage::{PreparationStage, PreparationStorageError, StorageContext},
    quantities::PreparedBytes,
};
const STORAGE: StorageContext = StorageContext::new(PreparationStage::MixedOccurrence);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(in crate::stream::mixed) struct MixedOccurrenceStorageQuote {
    width: MixedIngressQueueCount,
    pedals: MixedIngressQueueCount,
    bends: MixedBendScopeCapacity,
    backing: PreparedBytes,
}
impl MixedOccurrenceStorageQuote {
    pub(in crate::stream::mixed) fn for_shape(
        width: MixedIngressQueueCount,
        pedals: MixedIngressQueueCount,
        bends: MixedBendScopeCapacity,
    ) -> Result<Self, PreparationStorageError> {
        let mut backing = PreparedBytes::NONE;
        for term in [
            STORAGE.bytes::<CellUse<LedgerOccupant>>(width.as_usize())?,
            STORAGE.bytes::<Option<MixedLiveScope>>(width.as_usize())?,
            STORAGE.bytes::<Option<(MixedLiveScope, PedalLatch)>>(pedals.as_usize())?,
            STORAGE.bytes::<CellUse<Occupant>>(width.as_usize())?,
            STORAGE.bytes::<Option<MixedLiveScope>>(pedals.as_usize())?,
            STORAGE.bytes::<Option<(MixedLiveScope, Cents)>>(bends.as_usize())?,
        ] {
            backing = STORAGE.add(backing, term)?;
        }
        Ok(Self {
            width,
            pedals,
            bends,
            backing,
        })
    }
    pub(in crate::stream::mixed) const fn construction_backing_bound(self) -> PreparedBytes {
        self.retained_backing_bound()
    }
    pub(in crate::stream::mixed) const fn retained_backing_bound(self) -> PreparedBytes {
        self.backing
    }
    pub(in crate::stream::mixed) fn prepare(
        self,
    ) -> Result<
        (
            MixedOccurrenceLedger,
            MixedPedalLedger,
            MixedOccurrenceTable,
        ),
        PreparationStorageError,
    > {
        let prepared = (
            MixedOccurrenceLedger {
                cells: STORAGE.filled(
                    self.width.as_usize(),
                    CellUse::Free(LiveOccurrenceGeneration::FIRST),
                    "mixed merger occurrences",
                )?,
                scopes: STORAGE.filled(self.width.as_usize(), None, "mixed merger scopes")?,
            },
            MixedPedalLedger {
                cells: STORAGE.filled(self.pedals.as_usize(), None, "mixed pedal holds")?,
                reserved: 0,
                #[cfg(test)]
                redundant: EventCount::NONE,
            },
            MixedOccurrenceTable {
                cells: STORAGE.filled(
                    self.width.as_usize(),
                    CellUse::Free(LiveOccurrenceGeneration::FIRST),
                    "mixed audio occurrences",
                )?,
                pedals: STORAGE.filled(self.pedals.as_usize(), None, "mixed audio pedals")?,
                bends: STORAGE.filled(self.bends.as_usize(), None, "mixed audio bends")?,
                released_after_refusal: EventCount::NONE,
                released_after_panic: EventCount::NONE,
            },
        );
        let actual = STORAGE.add(
            STORAGE.add(
                prepared.0.retained_backing_bytes()?,
                prepared.1.retained_backing_bytes()?,
            )?,
            prepared.2.retained_backing_bytes()?,
        )?;
        if actual > self.construction_backing_bound() {
            return Err(STORAGE.capacity("mixed occurrence component"));
        }
        Ok(prepared)
    }
}
impl MixedOccurrenceLedger {
    pub(in crate::stream::mixed) fn retained_backing_bytes(
        &self,
    ) -> Result<PreparedBytes, PreparationStorageError> {
        STORAGE.add(
            STORAGE.bytes::<CellUse<LedgerOccupant>>(self.cells.capacity())?,
            STORAGE.bytes::<Option<MixedLiveScope>>(self.scopes.capacity())?,
        )
    }
}
impl MixedPedalLedger {
    pub(in crate::stream::mixed) fn retained_backing_bytes(
        &self,
    ) -> Result<PreparedBytes, PreparationStorageError> {
        STORAGE.bytes::<Option<(MixedLiveScope, PedalLatch)>>(self.cells.capacity())
    }
}
impl MixedOccurrenceTable {
    pub(in crate::stream::mixed) fn retained_backing_bytes(
        &self,
    ) -> Result<PreparedBytes, PreparationStorageError> {
        STORAGE.add(
            STORAGE.add(
                STORAGE.bytes::<CellUse<Occupant>>(self.cells.capacity())?,
                STORAGE.bytes::<Option<MixedLiveScope>>(self.pedals.capacity())?,
            )?,
            STORAGE.bytes::<Option<(MixedLiveScope, Cents)>>(self.bends.capacity())?,
        )
    }
}
