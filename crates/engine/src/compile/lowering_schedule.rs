//! The schedule under construction: operations, prepared records and buffer widths.
use super::*;
use crate::ir::EdgeId;

pub(super) struct Lowering {
    pub(super) ops: Vec<PlanOp>,
    pub(super) prepared_nodes: Vec<PreparedNode>,
    pub(super) widths: Vec<usize>,
    pub(super) rate: crate::oversampling::InstrumentRate,
    /// Records the compiler added beyond the authored nodes.
    pub(super) inserted: usize,
    states: usize,
}
impl Lowering {
    pub(super) const fn new() -> Self {
        Self {
            ops: Vec::new(),
            prepared_nodes: Vec::new(),
            widths: Vec::new(),
            rate: crate::oversampling::InstrumentRate::Base,
            inserted: 0,
            states: 0,
        }
    }
    pub(super) fn prepare(&mut self, prepared: PreparedNode) -> crate::plan::PreparedSlot {
        let slot = crate::plan::PreparedSlot::new(self.prepared_nodes.len());
        self.prepared_nodes.push(prepared);
        slot
    }
    pub(super) fn schedule(
        &mut self,
        descriptor: &NodeDescriptor,
        prepared: crate::plan::PreparedSlot,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        layout: ChannelLayout,
        role: NodeRole,
    ) -> (NodeSlot, BufferSlot) {
        let out = self.reserve_output(layout);
        let mut auxiliary = [None; crate::node::kernels::MAX_AUXILIARY_OUTPUTS];
        for (entry, port) in auxiliary.iter_mut().zip(
            descriptor
                .ports
                .iter()
                .filter(|p| p.direction() == crate::validate::PortDirection::Output)
                .skip(1),
        ) {
            *entry = Some(self.reserve_output(port.layout()));
        }
        let slot = self.schedule_into(descriptor, prepared, inputs, layout, out, role);
        if let Some(PlanOp::Node(step)) = self.ops.last_mut() {
            step.set_auxiliary(auxiliary);
        }
        (slot, out)
    }
    pub(super) fn reserve_output(&mut self, layout: ChannelLayout) -> BufferSlot {
        let out = BufferSlot::new(self.widths.len());
        self.widths
            .push(layout.channels() * QUANTUM_FRAMES as usize * self.rate.factor());
        out
    }
    pub(super) fn schedule_into(
        &mut self,
        descriptor: &NodeDescriptor,
        prepared: crate::plan::PreparedSlot,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        layout: ChannelLayout,
        out: BufferSlot,
        role: NodeRole,
    ) -> NodeSlot {
        let node = NodeSlot::new(self.states);
        let mut step = NodeStep::new(
            descriptor.kernel,
            node,
            prepared,
            out,
            layout,
            inputs,
            descriptor.in_place_safe,
        )
        .with_host_input(matches!(
            self.prepared_nodes.get(prepared.index()),
            Some(PreparedNode::AudioInput { .. })
        ))
        .with_role(role);
        step.processing_rate = self.rate;
        self.ops.push(PlanOp::Node(step));
        self.states += 1;
        node
    }
    pub(super) fn widen(
        &mut self,
        source: BufferSlot,
        layout: ChannelLayout,
        edge: EdgeId,
        conversion: crate::validate::Conversion,
        role: NodeRole,
        warnings: &mut Vec<CompileWarning>,
    ) -> BufferSlot {
        let copy = node::copy_descriptor();
        let prepared = self.prepare(node::prepare_copy());
        let (_, out) = self.schedule(
            &copy,
            prepared,
            crate::node::kernels::pair_inputs(Some(source), None),
            layout,
            role,
        );
        self.inserted += 1;
        warnings.push(CompileWarning::ConversionInserted { edge, conversion });
        out
    }
}
