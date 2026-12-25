//! Checked sample-reference resolution; shared PCM backing has separate custody.
use super::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
use crate::{
    ir::{GraphIr, IrNodeKind},
    plan::{PlanId, SampleSlot},
    quantities::PreparedBytes,
    sample::PreparedSample,
};

const STORAGE: StorageContext = StorageContext::new(PreparationStage::SampleSelection);

/// Conservative requested backing for sample-selection arrays, excluding shared PCM.
/// Sample records clone Arc ownership; this quote grants neither their source PCM
/// nor allocator overhead/RSS or any other compiler/renderer owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SampleSelectionStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl SampleSelectionStorageQuote {
    /// Bound all references as reached and distinct without allocating or reading PCM.
    pub fn for_references(count: PreparationEntries) -> Result<Self, PreparationStorageError> {
        let retained = STORAGE.bytes::<PreparedSample>(count.get())?;
        let transient = STORAGE.add(
            STORAGE.bytes::<bool>(count.get())?,
            STORAGE.bytes::<Option<SampleSlot>>(count.get())?,
        )?;
        Ok(Self {
            construction: STORAGE.add(retained, transient)?,
            retained,
        })
    }

    /// Price the immutable IR reference count; equal and unreached entries remain charged.
    pub fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        Self::for_references(PreparationEntries::new(ir.samples().len()))
    }

    /// Bound the overlapping reach flags, slot resolutions and retained record capacity.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }

    /// Bound the record array that passes to the compiled plan, including spare capacity.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}

pub(super) struct SampleSelection {
    pub(super) prepared_samples: Vec<PreparedSample>,
    pub(super) sample_slots: Vec<Option<SampleSlot>>,
}
impl SampleSelection {
    pub(super) fn new(ir: &GraphIr, plan: PlanId) -> Result<Self, PreparationStorageError> {
        // ADR-0026 clause 3: only references reached by sampler maps receive a slot.
        // Compare by full content, never just digest. First reached IR order wins,
        // so equal references share the original plan-local slot and PCM Arc.
        let mut reached = STORAGE.filled(ir.samples().len(), false, "sample reach flags")?;
        for node in ir.nodes() {
            if let IrNodeKind::Sampler { map, .. } | IrNodeKind::NoteSampler { map, .. } =
                node.kind()
                && let Some(map) = ir.map_of(map)
            {
                for zone in map.zones() {
                    if let Some(flag) = reached.get_mut(zone.sample().index()) {
                        *flag = true;
                    }
                }
            }
        }
        // The reached-reference count bounds distinct records. Spare duplicate slots
        // remain charged capacity; no shrink or conversion reallocates this array.
        let count = reached.iter().filter(|flag| **flag).count();
        let mut prepared_samples: Vec<PreparedSample> =
            STORAGE.reserve(count, "selected sample records")?;
        let mut sample_slots = STORAGE.reserve(ir.samples().len(), "sample reference slots")?;
        for (sample, reached) in ir.samples().iter().zip(reached.iter()) {
            let slot = if *reached {
                let index =
                    if let Some(index) = prepared_samples.iter().position(|held| held == sample) {
                        index
                    } else {
                        let index = prepared_samples.len();
                        STORAGE.push(
                            &mut prepared_samples,
                            sample.clone(),
                            "selected sample records",
                        )?;
                        index
                    };
                Some(SampleSlot::new(plan, index))
            } else {
                None
            };
            STORAGE.push(&mut sample_slots, slot, "sample reference slots")?;
        }
        Ok(Self {
            prepared_samples,
            sample_slots,
        })
    }
}

#[cfg(test)]
mod tests;
