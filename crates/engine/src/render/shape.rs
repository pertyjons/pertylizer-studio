//! The array lengths one prepared renderer needs, from the plan it renders.
use super::*;

pub(super) struct Shape {
    pub(super) records: usize,
    pub(super) script_values: usize,
    pub(super) voices: usize,
    pub(super) quantum_events: usize,
    pub(super) carry_samples: usize,
    pub(super) events: usize,
    pub(super) quanta: usize,
    pub(super) timed: usize,
    pub(super) adoption: usize,
}

impl Shape {
    pub(super) fn for_plan(plan: &CompiledPlan) -> Result<Self, CompileError> {
        let quantum = QUANTUM_FRAMES as usize;
        let max_block =
            plan.maximum_block_size()
                .as_usize()
                .ok_or(CompileError::ReportUnitMismatch {
                    field: crate::report::ResourceField::BufferScratchBytes,
                })?;
        let records = plan
            .ops()
            .iter()
            .filter(|op| matches!(op, PlanOp::Node(_)))
            .count();
        let quanta = max_block.div_ceil(quantum) + 1;
        let identities: usize = plan
            .note_producer_ranges()
            .iter()
            .map(|range| range.get() as usize)
            .sum();
        let writes_per_note = plan.max_writes_per_note().get();
        let boundary = identities * writes_per_note as usize;
        // The widest expansion of one event into timed writes.
        let writes = writes_per_note
            .saturating_mul(8)
            .max(plan.sample_positioned_fan_out().get())
            .max(plan.steal_expansion().get()) as usize;
        let quantum_events = plan.max_events_per_quantum().get() as usize;
        Ok(Self {
            records,
            script_values: if plan.needs_parameter_layers() {
                plan.parameter_targets().len()
            } else {
                0
            },
            voices: plan.voice_instances().get() as usize,
            quantum_events,
            carry_samples: (max_block + quantum) * plan.channel_layout().channels(),
            events: quantum_events * quanta,
            quanta,
            timed: quantum_events * writes
                + boundary
                + plan.modulated_sample_positioned_rows() as usize
                + records,
            adoption: boundary + records,
        })
    }
}
