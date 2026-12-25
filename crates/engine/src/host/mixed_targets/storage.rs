//! Bounded target binding and partition backing; moved input owners remain separate.
use super::*;
use crate::{
    compile::storage::{
        PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
    },
    quantities::PreparedBytes,
};
use std::{alloc::Layout, sync::atomic::AtomicUsize};
pub(super) const CONTEXT: StorageContext =
    StorageContext::new(PreparationStage::MixedTargetBinding);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedPartitionStorageQuote {
    nodes: PreparationEntries,
    rows: PreparationEntries,
    groups: PreparationEntries,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl MixedPartitionStorageQuote {
    /// One full shared partition view plus its bounded construction scratch.
    /// Plan, input, outer binding checks and parent headers are separate charges.
    pub fn for_plan(plan: &CompiledPlan) -> Result<Self, PreparationStorageError> {
        Self::for_shape(
            PreparationEntries::new(
                plan.ops()
                    .iter()
                    .filter(|op| matches!(op, PlanOp::Node(_)))
                    .count(),
            ),
            PreparationEntries::new(plan.parameter_targets().len()),
            PreparationEntries::new(plan.parameter_addresses().len()),
        )
    }
    pub fn for_shape(
        nodes: PreparationEntries,
        rows: PreparationEntries,
        groups: PreparationEntries,
    ) -> Result<Self, PreparationStorageError> {
        let store = CONTEXT;
        let mut retained = MixedInstancePartition::shared_body_backing_bytes()?;
        for _ in 0..4 {
            retained = store.add(retained, store.bytes::<NodeSlot>(nodes.get())?)?;
            retained = store.add(retained, store.bytes::<ParameterRow>(rows.get())?)?;
        }
        retained = store.add(
            retained,
            store.bytes::<MixedRestorationGroup>(groups.get())?,
        )?;
        let mut construction = retained;
        for scratch in [
            store.bytes::<(NodeSlot, NodeRole)>(nodes.get())?,
            store.bytes::<bool>(nodes.get())?,
            store.bytes::<bool>(rows.get())?,
        ] {
            construction = store.add(construction, scratch)?;
        }
        Ok(Self {
            nodes,
            rows,
            groups,
            construction,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_view_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    pub(super) const fn nodes(self) -> usize {
        self.nodes.get()
    }
    pub(super) const fn rows(self) -> usize {
        self.rows.get()
    }
    pub(super) const fn groups(self) -> usize {
        self.groups.get()
    }
}
impl MixedInstancePartition {
    fn shared_body_backing_bytes() -> Result<PreparedBytes, PreparationStorageError> {
        let overflow = || PreparationStorageError::Layout {
            stage: PreparationStage::MixedTargetBinding,
        };
        let layout = Layout::new::<[AtomicUsize; 2]>()
            .extend(Layout::new::<Self>())
            .map_err(|_| overflow())?
            .0
            .pad_to_align();
        Ok(PreparedBytes::measured(
            u64::try_from(layout.size()).map_err(|_| overflow())?,
        ))
    }
    /// Full immutable Arc body and array capacities. Every retained alias pays
    /// this fee; the parent that holds its Arc charges its own inline header.
    pub fn retained_view_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        let store = CONTEXT;
        let mut bytes = Self::shared_body_backing_bytes()?;
        for nodes in [
            &self.compiled_nodes,
            &self.live_nodes,
            &self.shared_sum_nodes,
            &self.global_nodes,
        ] {
            bytes = store.add(bytes, store.bytes::<NodeSlot>(nodes.capacity())?)?;
        }
        for rows in [
            &self.compiled_rows,
            &self.live_rows,
            &self.shared_sum_rows,
            &self.global_rows,
        ] {
            bytes = store.add(bytes, store.bytes::<ParameterRow>(rows.capacity())?)?;
        }
        store.add(
            bytes,
            store.bytes::<MixedRestorationGroup>(self.restoration_groups.capacity())?,
        )
    }
}

/// New backing introduced by target admission. Moved plan/stream/controller Vec
/// backing and the inline parent are separate charges, including during construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedTargetStorageQuote {
    partition: MixedPartitionStorageQuote,
    slots: PreparationEntries,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl MixedTargetStorageQuote {
    /// Pure borrowed inspection; does not validate input, allocate or issue identities.
    pub fn for_input(
        plan: &CompiledPlan,
        input: &MixedCompiledInput,
        controllers: &[MixedControllerRoute],
    ) -> Result<Self, PreparationStorageError> {
        Self::for_shape(
            MixedPartitionStorageQuote::for_plan(plan)?,
            PreparationEntries::new(input.events().len().min(plan.note_targets().len())),
            PreparationEntries::new(controllers.len()),
        )
    }
    pub fn for_shape(
        partition: MixedPartitionStorageQuote,
        slots: PreparationEntries,
        controllers: PreparationEntries,
    ) -> Result<Self, PreparationStorageError> {
        let store = CONTEXT;
        let mut retained = partition.retained_view_backing_bound();
        for term in [
            store.bytes::<NoteSlot>(slots.get())?,
            shared_body(Layout::new::<CompiledPlan>())?,
            shared_array::<MixedControllerRoute>(controllers.get())?,
        ] {
            retained = store.add(retained, term)?;
        }
        let mut construction = store.add(
            retained,
            PreparedBytes::measured(
                partition.construction_backing_bound().get()
                    - partition.retained_view_backing_bound().get(),
            ),
        )?;
        for _ in 0..2 {
            construction = store.add(construction, store.bytes::<NodeSlot>(partition.nodes())?)?;
            construction =
                store.add(construction, store.bytes::<ParameterRow>(partition.rows())?)?;
        }
        construction = store.add(
            construction,
            store.bytes::<(usize, MixedControllerRoute)>(controllers.get())?,
        )?;
        // A refusal drops new arrays, then allocates the recoverable input owner.
        construction = PreparedBytes::measured(
            construction
                .get()
                .max(store.bytes::<MixedTargetFailure>(1)?.get()),
        );
        Ok(Self {
            partition,
            slots,
            construction,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_new_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    pub(super) const fn nodes(self) -> usize {
        self.partition.nodes()
    }
    pub(super) const fn rows(self) -> usize {
        self.partition.rows()
    }
    pub(super) const fn slots(self) -> usize {
        self.slots.get()
    }
}
fn shared_body(body: Layout) -> Result<PreparedBytes, PreparationStorageError> {
    let overflow = || PreparationStorageError::Layout {
        stage: PreparationStage::MixedTargetBinding,
    };
    let layout = Layout::new::<[AtomicUsize; 2]>()
        .extend(body)
        .map_err(|_| overflow())?
        .0
        .pad_to_align();
    Ok(PreparedBytes::measured(
        u64::try_from(layout.size()).map_err(|_| overflow())?,
    ))
}
fn shared_array<T>(n: usize) -> Result<PreparedBytes, PreparationStorageError> {
    shared_body(
        Layout::array::<T>(n).map_err(|_| PreparationStorageError::Layout {
            stage: PreparationStage::MixedTargetBinding,
        })?,
    )
}
pub(super) fn insert_unique<T: Ord>(
    out: &mut Vec<T>,
    value: T,
    role: &'static str,
) -> Result<(), PreparationStorageError> {
    if let Err(index) = out.binary_search(&value) {
        if out.len() == out.capacity() {
            return Err(CONTEXT.capacity(role));
        }
        out.insert(index, value);
    }
    Ok(())
}
pub(super) fn sort_controllers(
    routes: &mut [MixedControllerRoute],
) -> Result<(), PreparationStorageError> {
    let mut indexed = CONTEXT.reserve(routes.len(), "binding controller order")?;
    for (index, route) in routes.iter().copied().enumerate() {
        CONTEXT.push(&mut indexed, (index, route), "binding controller order")?;
    }
    // Explicit original positions preserve stable equal-cell diagnostics while
    // using the allocation-free O(n log n) sort over quoted scratch.
    indexed.sort_unstable_by_key(|(index, route)| (route.key(), *index));
    for (route, (_, sorted)) in routes.iter_mut().zip(indexed) {
        *route = sorted;
    }
    Ok(())
}

impl MixedTargetAdmission {
    /// Actual new shared bodies and retained arrays. Moved input deep backing and
    /// the parent's inline header remain separate, as in the preallocation quote.
    pub fn retained_new_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        CONTEXT.add(
            self.target_metadata_backing_bytes()?,
            shared_body(Layout::new::<CompiledPlan>())?,
        )
    }
    pub(super) fn target_metadata_backing_bytes(
        &self,
    ) -> Result<PreparedBytes, PreparationStorageError> {
        let store = CONTEXT;
        let mut bytes = self.partition.retained_view_backing_bytes()?;
        for term in [
            self.compiled_slots_backing_bytes()?,
            self.controller_view_backing_bytes()?,
        ] {
            bytes = store.add(bytes, term)?;
        }
        Ok(bytes)
    }
    /// Actual retained note-slot array, excluding the parent's inline Vec header.
    pub fn compiled_slots_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        CONTEXT.bytes::<NoteSlot>(self.compiled_slots.capacity())
    }
    /// Full shared controller slice, charged independently by each retained owner.
    pub fn controller_view_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        controller_view_bytes(&self.controllers)
    }
}

/// Shared controller body counted per owner, independently of the admission wrapper.
pub(crate) fn controller_view_bytes(
    routes: &[MixedControllerRoute],
) -> Result<PreparedBytes, PreparationStorageError> {
    shared_array::<MixedControllerRoute>(routes.len())
}
