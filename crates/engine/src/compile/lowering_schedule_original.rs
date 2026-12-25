//! Complete parente8dad765 state and helper algorithms; visibility adapters only.
use super::*;
/// What lowering accumulates while it walks the schedule.
pub(super) struct Lowering {
    pub(super) ops: Vec<PlanOp>,
    pub(super) prepared_nodes: Vec<PreparedNode>,
    /// Each authored node's declared timing at the stream's rate (`SOUND-INV-033`).
    pub(super) node_timings: Vec<(NodeId, crate::node::NodeTiming)>,
    /// One width per virtual buffer, in samples: `c * Q` for a signal of `c` channels.
    ///
    /// ADR-0041 clause 2. Lowering is where a signal's channel count is known — it comes
    /// from the port and its edge — and the arena is handed the widths rather than
    /// deriving them, because deriving them would make it a second authority on layout.
    pub(super) widths: Vec<usize>,
    pub(super) inserted: usize,
    /// How many state records have been scheduled: the next [`NodeSlot`]. Distinct from the
    /// prepared count since `P06-S001`, because a voice-scope node has one prepared record and
    /// one state per instance.
    pub(super) states: usize,
}

impl Lowering {
    /// Hold one prepared record, shared by every instance scheduled over it.
    pub(super) fn prepare(&mut self, prepared: PreparedNode) -> crate::plan::PreparedSlot {
        let slot = crate::plan::PreparedSlot::new(self.prepared_nodes.len());
        self.prepared_nodes.push(prepared);
        slot
    }

    /// Schedule one node: its prepared record, its output buffer, its step.
    ///
    /// The one place a step is built, so an authored node and a compiler-inserted
    /// operation are scheduled by the same code and the arena cannot tell them apart.
    pub(super) fn schedule(
        &mut self,
        descriptor: &NodeDescriptor,
        prepared: crate::plan::PreparedSlot,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        layout: ChannelLayout,
        role: NodeRole,
    ) -> Result<(NodeSlot, BufferSlot), storage::PreparationStorageError> {
        let out = BufferSlot::new(self.widths.len());
        // ADR-0041 clause 2: the width is the layout's channel count times the quantum, and
        // it is decided here, where the port's layout is known.
        self.widths
            .push(layout.channels().saturating_mul(QUANTUM_FRAMES as usize));
        let mut auxiliary = [None; crate::node::kernels::MAX_AUXILIARY_OUTPUTS];
        for (ordinal, port) in descriptor
            .ports
            .iter()
            .filter(|p| p.direction() == crate::validate::PortDirection::Output)
            .skip(1)
            .enumerate()
        {
            let aux = BufferSlot::new(self.widths.len());
            self.widths.push(
                port.layout()
                    .channels()
                    .saturating_mul(QUANTUM_FRAMES as usize),
            );
            if let Some(slot) = auxiliary.get_mut(ordinal) {
                *slot = Some(aux);
            }
        }
        let slot = self.schedule_into(descriptor, prepared, inputs, layout, out, role)?;
        if let Some(PlanOp::Node(step)) = self.ops.last_mut() {
            step.set_auxiliary(auxiliary);
        }
        Ok((slot, out))
    }

    /// Schedule the compiler's widening of a narrower signal into `layout` (`SOUND-INV-014`):
    /// one copy writing each sample into every channel of one wider region, with the
    /// conversion recorded in the warnings so a reader of the outcome need not infer it from
    /// the operation list.
    pub(super) fn widen(
        &mut self,
        source: BufferSlot,
        layout: ChannelLayout,
        edge: crate::ir::EdgeId,
        conversion: crate::validate::Conversion,
        role: NodeRole,
        warnings: &mut Vec<CompileWarning>,
    ) -> Result<BufferSlot, storage::PreparationStorageError> {
        let copy = node::copy_descriptor();
        let prepared = self.prepare(node::prepare_copy());
        let (_, out) = self.schedule(
            &copy,
            prepared,
            crate::node::kernels::pair_inputs(Some(source), None),
            layout,
            role,
        )?;
        self.inserted += 1;
        warnings.push(CompileWarning::ConversionInserted { edge, conversion });
        Ok(out)
    }

    /// Schedule one step writing an **existing** buffer: the voice sum's accumulate, whose
    /// output is the sum region its second input also names (`P06-S001`).
    pub(super) fn schedule_into(
        &mut self,
        descriptor: &NodeDescriptor,
        prepared: crate::plan::PreparedSlot,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        layout: ChannelLayout,
        out: BufferSlot,
        role: NodeRole,
    ) -> Result<NodeSlot, storage::PreparationStorageError> {
        let node = NodeSlot::new(self.states);
        self.states += 1;
        self.ops.push(PlanOp::Node(
            NodeStep::new(
                descriptor.kernel,
                node,
                prepared,
                out,
                layout,
                inputs,
                descriptor.in_place_safe,
            )?
            .with_host_input(matches!(
                self.prepared_nodes.get(prepared.index()),
                Some(PreparedNode::AudioInput { .. })
            ))
            .with_role(role),
        ));
        Ok(node)
    }
}
