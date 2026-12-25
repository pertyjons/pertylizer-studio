//! Complete immutable plan view, including each nested/shared payload in full.
use super::*;
use crate::{
    compile::storage::{PreparationStage, PreparationStorageError, StorageContext},
    quantities::PreparedBytes,
};
use std::{alloc::Layout, sync::atomic::AtomicUsize};
const STORAGE: StorageContext = StorageContext::new(PreparationStage::PlanView);
fn layout_error() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::PlanView,
    }
}
impl CompiledPlan {
    /// Full backing reachable through one Arc-owned plan view. Every retained
    /// alias pays this fee, even when PCM and selector bodies are physically shared.
    /// The parent's inline Arc header and allocator overhead are separate.
    pub fn retained_view_backing_bytes(&self) -> Result<PreparedBytes, PreparationStorageError> {
        let body = Layout::new::<[AtomicUsize; 2]>()
            .extend(Layout::new::<Self>())
            .map_err(|_| layout_error())?
            .0
            .pad_to_align();
        let mut bytes =
            PreparedBytes::measured(u64::try_from(body.size()).map_err(|_| layout_error())?);
        macro_rules! arrays { ($($field:ident: $ty:ty),+ $(,)?) => { $(bytes = STORAGE.add(bytes, STORAGE.bytes::<$ty>(self.$field.capacity())?)?;)+ }; }
        arrays!(
            ops: PlanOp, regions: BufferRegion, prepared_scripts: crate::script::PreparedScript,
            prepared_nodes: PreparedNode, node_timings: (NodeId, crate::node::NodeTiming),
            non_voice_state_nodes: (NodeId, crate::ir::ExecutionScope, NodeSlot),
            authored_state_nodes: (NodeId, crate::ir::ExecutionScope, NodeSlot),
            parameter_targets: ParameterTarget, parameter_addresses: ParameterAddress,
            taps: TapTarget, tap_addresses: TapAddress, channels: ChannelRecord, buses: BusRecord,
            sends: SendRecord, note_targets: NoteTarget, note_addresses: NoteAddress,
            note_magnitudes: NoteMagnitudeTarget, prepared_tunings: crate::tuning::PreparedTuning,
            prepared_samples: crate::sample::PreparedSample, note_producer_ranges: HeldNoteCount,
            note_producer_holds: EventCount, voice_group_grants: crate::ir::VoiceGroupGrant,
            authored_sources: crate::ir::AuthoredSourceDeclaration, instance_groups: NodeSlot,
            instance_group_owners: VoiceGroupIndex, sum_groups: NodeSlot,
            sum_group_owners: VoiceGroupIndex, voice_identity_map: VoiceIdentityEntry,
            delayed_modulation_voices: Option<VoiceInstanceIndex>,
        );
        bytes = STORAGE.add(
            bytes,
            STORAGE.bytes::<crate::sample::prepared::PreparedSamplerMap>(
                self.prepared_sampler_maps.len(),
            )?,
        )?;
        for op in &self.ops {
            if let PlanOp::Node(step) = op {
                bytes = STORAGE.add(bytes, step.input_storage_bytes()?)?;
            }
        }
        for script in &self.prepared_scripts {
            bytes = STORAGE.add(bytes, script.storage_backing_bytes()?)?;
        }
        for sample in &self.prepared_samples {
            let payload = sample
                .storage_backing_bytes()
                .map_err(|error| match error {
                    crate::sample::SampleStorageError::Layout => layout_error(),
                    crate::sample::SampleStorageError::Capacity => {
                        STORAGE.capacity("prepared sample view")
                    }
                })?;
            bytes = STORAGE.add(bytes, payload)?;
        }
        for map in &self.prepared_sampler_maps {
            bytes = STORAGE.add(bytes, map.storage_backing_bytes()?)?;
        }
        bytes = STORAGE.add(bytes, self.producer_programs.storage_backing_bytes()?)?;
        STORAGE.add(bytes, self.path_latencies.storage_backing_bytes()?)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod capacity_tests;
