//! Renderer construction quotes and actual retained views; construction inputs are separate.
use super::*;
use crate::compile::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, ProducerRuntimeStorageQuote,
    StorageContext,
};
use crate::identity::IdentityConstructionStorageQuote;
use crate::quantities::PreparedBytes;

pub(super) const STORAGE: StorageContext = StorageContext::new(PreparationStage::Renderer);
fn layout() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::Renderer,
    }
}
pub(super) fn add(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_add(b).ok_or_else(layout)
}
pub(super) fn mul(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_mul(b).ok_or_else(layout)
}
fn count(n: u32) -> Result<usize, PreparationStorageError> {
    usize::try_from(n).map_err(|_| layout())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) records: PreparationEntries,
    pub(super) record_ends: PreparationEntries,
    pub(super) parameters: PreparationEntries,
    pub(super) script_values: PreparationEntries,
    pub(super) delayed_modulations: PreparationEntries,
    pub(super) ramps: PreparationEntries,
    pub(super) voices: PreparationEntries,
    pub(super) voice_pitch_samples: PreparationEntries,
    pub(super) quantum_events: PreparationEntries,
    pub(super) carry_samples: PreparationEntries,
    pub(super) arena: PreparationEntries,
    pub(super) events: PreparationEntries,
    pub(super) quanta: PreparationEntries,
    pub(super) timed: PreparationEntries,
    pub(super) adoption: PreparationEntries,
}
impl Shape {
    fn for_plan(plan: &CompiledPlan) -> Result<Self, CompileError> {
        let quantum = usize::try_from(QUANTUM_FRAMES).map_err(|_| layout())?;
        // Preserve the constructor's existing first validation.
        let max_block =
            plan.maximum_block_size()
                .as_usize()
                .ok_or(CompileError::ReportUnitMismatch {
                    field: crate::report::ResourceField::MaximumBlockSize,
                })?;
        let records = plan
            .ops()
            .iter()
            .filter(|op| matches!(op, PlanOp::Node(_)))
            .count();
        let parameters = plan.parameter_targets().len();
        let ramps = plan
            .parameter_targets()
            .iter()
            .filter(|target| {
                target.node.index() < records
                    && matches!(target.rate, crate::plan::ControlRate::Quantum)
            })
            .try_fold(0, |sum, target| add(sum, target.processing_rate.factor()))?;
        let quanta = add(max_block.div_ceil(quantum), 1)?;
        let identities = plan
            .note_producer_ranges()
            .iter()
            .try_fold(0, |n, range| add(n, count(range.get())?))?;
        let boundary = mul(identities, count(plan.max_writes_per_note().get())?)?;
        // Same widest-event rule, refusing overflow rather than saturating its release width.
        let release = plan
            .max_writes_per_note()
            .get()
            .checked_mul(8)
            .ok_or_else(layout)?;
        let writes = count(
            release
                .max(plan.sample_positioned_fan_out().get())
                .max(plan.steal_expansion().get()),
        )?;
        let events = count(plan.max_events_per_quantum().get())?;
        let timed = add(
            add(
                add(mul(events, writes)?, boundary)?,
                count(plan.producer_programs.internal_bound.get())?,
            )?,
            add(count(plan.modulated_sample_positioned_rows())?, records)?,
        )?;
        let voices = count(plan.voice_instances().get())?;
        Ok(Self {
            records: PreparationEntries::new(records),
            record_ends: PreparationEntries::new(add(records, 1)?),
            parameters: PreparationEntries::new(parameters),
            script_values: PreparationEntries::new(if plan.needs_parameter_layers() {
                parameters
            } else {
                0
            }),
            delayed_modulations: PreparationEntries::new(plan.delayed_modulation_voices().len()),
            ramps: PreparationEntries::new(mul(ramps, quantum)?),
            voices: PreparationEntries::new(voices),
            voice_pitch_samples: PreparationEntries::new(mul(voices, quantum)?),
            quantum_events: PreparationEntries::new(events),
            carry_samples: PreparationEntries::new(mul(
                add(max_block, quantum)?,
                plan.channel_layout().channels(),
            )?),
            arena: PreparationEntries::new(plan.arena_samples()),
            events: PreparationEntries::new(mul(events, quanta)?),
            quanta: PreparationEntries::new(quanta),
            timed: PreparationEntries::new(timed),
            adoption: PreparationEntries::new(add(boundary, records)?),
        })
    }

    fn retained(self) -> Result<PreparedBytes, PreparationStorageError> {
        let mut bytes = PreparedBytes::NONE;
        // Each term corresponds to one retained array in prepare_mixed. History payloads
        // are counted separately by walking the scheduled steps, without initializing state.
        for term in [
            STORAGE.bytes::<NodeState>(self.records.get())?,
            STORAGE.bytes::<slot::SlotState>(self.parameters.get())?,
            STORAGE.bytes::<crate::script::ParameterLayers>(self.script_values.get())?,
            STORAGE.bytes::<usize>(self.record_ends.get())?,
            STORAGE.bytes::<usize>(self.parameters.get())?,
            STORAGE.bytes::<f32>(self.ramps.get())?,
            STORAGE.bytes::<Box<[f32]>>(self.records.get())?,
            STORAGE.bytes::<bool>(self.parameters.get())?,
            STORAGE.bytes::<f32>(self.delayed_modulations.get())?,
            STORAGE.bytes::<TimedControl>(self.voices.get())?,
            STORAGE.bytes::<PrepassMarks>(self.voices.get())?,
            STORAGE.bytes::<VoiceArticulationLane>(self.voices.get())?,
            STORAGE
                .bytes::<crate::articulation::VoicePitchSample>(self.voice_pitch_samples.get())?,
            STORAGE.bytes::<TimedArticulation>(self.quantum_events.get())?,
            STORAGE.bytes::<u16>(self.records.get())?,
            STORAGE.bytes::<f32>(self.carry_samples.get())?,
            STORAGE.bytes::<f32>(self.carry_samples.get())?,
            STORAGE.bytes::<f32>(self.arena.get())?,
            STORAGE.bytes::<DueEvent>(self.events.get())?,
            STORAGE.bytes::<u32>(self.quanta.get())?,
            STORAGE.bytes::<TimedControl>(self.timed.get())?,
            STORAGE.bytes::<TimedControl>(self.adoption.get())?,
            STORAGE.bytes::<usize>(self.adoption.get())?,
            STORAGE.bytes::<u32>(self.record_ends.get())?,
            STORAGE.bytes::<u32>(self.records.get())?,
        ] {
            bytes = STORAGE.add(bytes, term)?;
        }
        Ok(bytes)
    }
}

/// Backing for one renderer construction, including registry and producer-runtime arrays.
/// The input Arc/plan, later mixed bindings, inline headers and allocator overhead are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct RendererStorageQuote {
    pub(super) shape: Shape,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl RendererStorageQuote {
    /// Allocation-free metadata inspection; initializes no node state and issues no identity.
    pub fn for_plan(plan: &CompiledPlan) -> Result<Self, CompileError> {
        let shape = Shape::for_plan(plan)?;
        let mut retained = shape.retained()?;
        for op in plan.ops() {
            if let PlanOp::Node(step) = op
                && let Some(prepared) = plan.prepared_nodes().get(step.prepared().index())
                && step.node().index() < shape.records.get()
            {
                let samples = mul(
                    crate::node::kernels::history_frames(prepared),
                    step.out_layout().channels(),
                )?;
                retained = STORAGE.add(retained, STORAGE.bytes::<f32>(samples)?)?;
            }
        }
        let registry = IdentityConstructionStorageQuote::for_plan(plan)
            .map_err(crate::identity::IdentityError::from)?;
        retained = STORAGE.add(retained, registry.registry_backing_bound())?;
        let producer = ProducerRuntimeStorageQuote::for_counts(
            PreparationEntries::new(plan.producer_programs.authored.len()),
            plan.producer_programs.internal_bound,
        )?;
        retained = STORAGE.add(retained, producer.backing_bound())?;
        let scratch = STORAGE.bytes::<usize>(shape.records.get())?;
        Ok(Self {
            shape,
            retained,
            construction: STORAGE.add(STORAGE.add(retained, scratch)?, scratch)?,
        })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}

impl PreparedRenderer {
    /// Actual owned backing plus the complete plan and bound partition views.
    /// The inline renderer header and allocator overhead are separate charges.
    pub fn retained_backing_bytes(&self) -> Result<PreparedBytes, CompileError> {
        let store = STORAGE;
        let mut bytes = self.plan.retained_view_backing_bytes()?;
        macro_rules! arrays {
            ($($field:ident: $ty:ty),+ $(,)?) => { $(
                bytes = store.add(bytes, store.bytes::<$ty>(self.$field.capacity())?)?;
            )+ };
        }
        arrays!(
            node_states: NodeState,
            parameter_slots: slot::SlotState,
            script_values: crate::script::ParameterLayers,
            ramp_starts: usize,
            ramp_offsets: usize,
            ramp_buffers: f32,
            history: Box<[f32]>,
            modulated: bool,
            delayed_modulations: f32,
            prepass_resets: TimedControl,
            prepass_marks: PrepassMarks,
            voice_articulations: VoiceArticulationLane,
            voice_pitch_buffers: crate::articulation::VoicePitchSample,
            voice_art_events: TimedArticulation,
            record_instance: u16,
            input_carry: f32,
            output_carry: f32,
            buffers: f32,
            event_scratch: DueEvent,
            quantum_counts: u32,
            timed_controls: TimedControl,
            adoption_gates: TimedControl,
            adoption_gate_slots: usize,
            control_starts: u32,
            control_fill: u32,
        );
        for buffer in &self.history {
            bytes = store.add(bytes, store.bytes::<f32>(buffer.len())?)?;
        }
        bytes = store.add(
            bytes,
            self.live_notes
                .retained_backing_bytes()
                .map_err(crate::identity::IdentityError::from)?,
        )?;
        bytes = store.add(bytes, self.producer_runtime.storage_backing_bytes()?)?;
        if let Some(partition) = &self.mixed_partition {
            bytes = store.add(bytes, partition.retained_view_backing_bytes()?)?;
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
