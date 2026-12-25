//! Checked schedule arrays; input boxes and every other preparation owner are separate.
use super::storage::{
    NodeStepStorageQuote, PreparationEntries, PreparationStage, PreparationStorageError,
    StorageContext,
};
use super::*;
use crate::ir::{EdgeId, ExecutionScope, SignalDomain};
use crate::validate::{FanIn, PortDirection};
const STORAGE: StorageContext = StorageContext::new(PreparationStage::LoweringSchedule);
/// Requested record bounds, not authored identities or actual scheduled slot values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoweringScheduleShape {
    prepared: PreparationEntries,
    steps: PreparationEntries,
    widths: PreparationEntries,
    timings: PreparationEntries,
    operations: PreparationEntries,
}
impl LoweringScheduleShape {
    /// Describe immutable prepared rows, state steps, buffers, timing rows and operations.
    pub const fn new(
        prepared: PreparationEntries,
        steps: PreparationEntries,
        widths: PreparationEntries,
        timings: PreparationEntries,
        operations: PreparationEntries,
    ) -> Self {
        Self {
            prepared,
            steps,
            widths,
            timings,
            operations,
        }
    }
    /// Count the same immutable graph, validation and latency metadata without allocation.
    /// Bounds include conservative first-cable sum work and absent-source operations.
    pub fn for_graph(
        ir: &GraphIr,
        validated: &Validated,
        paths: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        let (mut authored, mut base, mut feedback, mut outputs) =
            (0_usize, 0_usize, 0_usize, 0_usize);
        let mut auxiliary_widths = 0;
        for node in ir.nodes() {
            let count = scope_instances(ir, node.scope())?;
            auxiliary_widths = add(
                auxiliary_widths,
                mul(ir.output_count(node.id()).saturating_sub(1), count)?,
            )?;
            if ir.descriptor(node.kind()).is_some() {
                authored = add(authored, 1)?;
                base = add(base, count)?;
            } else {
                outputs = add(outputs, 1)?;
            }
            if matches!(node.kind(), IrNodeKind::FeedbackDelay) {
                feedback = add(feedback, 1)?;
            }
        }
        check_latency_order(paths.edges().iter().map(|edge| edge.edge()))?;
        let mut conversions = validated.conversions().iter().peekable();
        let (mut widening, mut compensation, mut summed, mut matched_paths) =
            (0_usize, 0_usize, 0_usize, 0_usize);
        for edge in ir.edges() {
            let target = ir
                .node(edge.to().0)
                .ok_or_else(|| STORAGE.capacity("schedule edge target"))?;
            let count = scope_instances(ir, target.scope())?;
            let descriptor = ir.descriptor(target.kind());
            let (mut ports, mut sum_ports) = (0_usize, 0_usize);
            if let Some(ref descriptor) = descriptor {
                for port in &descriptor.ports {
                    if port.direction() == PortDirection::Input && port.id() == edge.to().1 {
                        ports = add(ports, 1)?;
                        if port.fan_in() == FanIn::Summed {
                            sum_ports = add(sum_ports, 1)?;
                        }
                    }
                }
            }
            let path = paths
                .edges()
                .binary_search_by_key(&edge.id(), |row| row.edge())
                .ok()
                .and_then(|at| paths.edges().get(at));
            let eligible = latency_eligible(edge.domain(), target.kind());
            if let Some(path) = path {
                matched_paths = add(matched_paths, 1)?;
                if !eligible {
                    return Err(STORAGE.capacity("unexpected schedule latency edge"));
                }
                if path.compensation() != FrameCount::ZERO {
                    compensation = add(compensation, mul(ports, count)?)?;
                }
            } else if eligible {
                return Err(STORAGE.capacity("missing schedule latency edge"));
            }
            if conversions.peek().is_some_and(|row| row.edge == edge.id()) {
                if conversions.next().is_none() {
                    return Err(STORAGE.capacity("schedule conversion scan"));
                }
                let copies = if descriptor.is_some() {
                    mul(ports, count)?
                } else {
                    1
                };
                let copies = add(
                    copies,
                    usize::from(matches!(target.kind(), IrNodeKind::FeedbackDelay)),
                )?;
                widening = add(widening, copies)?;
            }
            summed = add(summed, mul(sum_ports, count)?)?;
        }
        if conversions.next().is_some() {
            return Err(STORAGE.capacity("schedule conversion scan"));
        }
        if matched_paths != paths.edges().len() {
            return Err(STORAGE.capacity("unknown schedule latency edge"));
        }
        let steals = ir.declarations().stealing.steals();
        let mut boundary = 0_usize;
        let mut sums = 0_usize;
        for id in ir.voice_sum_sources() {
            let Some(node) = ir.node(*id) else {
                continue;
            };
            let count = scope_instances(ir, node.scope())?;
            if count > 1 || steals {
                let ports = ir.output_count(*id);
                boundary = add(boundary, ports)?;
                sums = add(sums, mul(ports, count)?)?;
            }
        }
        let converters = ir.decimator_ports();
        let extra = add(
            add(widening, compensation)?,
            add(add(summed, sums)?, converters)?,
        )?;
        let steps = add(base, extra)?;
        let prepared = add(authored, extra)?;
        let widths = add(
            add(auxiliary_widths, converters)?,
            add(add(base, widening)?, add(compensation, boundary)?)?,
        )?;
        let mut modulation_ops = 0_usize;
        for modulation in ir.modulations() {
            let target = ir
                .node(modulation.target().0)
                .ok_or_else(|| STORAGE.capacity("schedule modulation target"))?;
            let matches = ir.descriptor(target.kind()).map_or(0, |d| {
                d.controls
                    .iter()
                    .filter(|s| s.parameter == modulation.target().1 && s.law.admits_writes())
                    .count()
            });
            modulation_ops = add(
                modulation_ops,
                mul(matches, scope_instances(ir, target.scope())?)?,
            )?;
            if let crate::ir::IrModulationSource::Signal {
                node: source_node,
                timing: crate::ir::ModulationTiming::PreviousQuantum,
                ..
            } = modulation.source_kind()
            {
                let source = ir
                    .node(source_node)
                    .ok_or_else(|| STORAGE.capacity("schedule modulation source"))?;
                modulation_ops = add(modulation_ops, scope_instances(ir, source.scope())?)?;
            }
        }
        let operations = add(add(steps, modulation_ops)?, add(feedback, outputs)?)?;
        Ok(Self::new(
            PreparationEntries::new(prepared),
            PreparationEntries::new(steps),
            PreparationEntries::new(widths),
            PreparationEntries::new(authored),
            PreparationEntries::new(operations),
        ))
    }
}
const fn layout() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::LoweringSchedule,
    }
}
fn add(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_add(b).ok_or_else(layout)
}
fn mul(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_mul(b).ok_or_else(layout)
}
fn scope_instances(ir: &GraphIr, scope: ExecutionScope) -> Result<usize, PreparationStorageError> {
    usize::try_from(ir.scope_voice_instances(scope).get()).map_err(|_| layout())
}
fn latency_eligible(domain: SignalDomain, kind: IrNodeKind) -> bool {
    domain != SignalDomain::Event && !matches!(kind, IrNodeKind::FeedbackDelay)
}
fn check_latency_order(ids: impl Iterator<Item = EdgeId>) -> Result<(), PreparationStorageError> {
    let mut previous = None;
    for id in ids {
        if previous.is_some_and(|last| last >= id) {
            return Err(STORAGE.capacity("schedule latency order"));
        }
        previous = Some(id);
    }
    Ok(())
}
/// Four-array bounds plus a separate bound for the existing single-record step inputs.
/// Allocator overhead/RSS, inline headers and all other preparation owners are excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoweringScheduleStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
    inputs: PreparedBytes,
}
impl LoweringScheduleStorageQuote {
    /// Check array layouts/sums; step input boxes keep their separate Lowering stage.
    pub fn for_shape(shape: LoweringScheduleShape) -> Result<Self, PreparationStorageError> {
        let retained = STORAGE.add(
            STORAGE.add(
                STORAGE.bytes::<PlanOp>(shape.operations.get())?,
                STORAGE.bytes::<PreparedNode>(shape.prepared.get())?,
            )?,
            STORAGE.bytes::<(NodeId, crate::node::NodeTiming)>(shape.timings.get())?,
        )?;
        Ok(Self {
            construction: STORAGE.add(retained, STORAGE.bytes::<usize>(shape.widths.get())?)?,
            retained,
            inputs: NodeStepStorageQuote::for_steps(shape.steps)?.backing_bound(),
        })
    }
    /// Count borrowed metadata without executing musical sources or allocating scratch.
    pub fn for_graph(
        ir: &GraphIr,
        validated: &Validated,
        paths: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        Self::for_shape(LoweringScheduleShape::for_graph(ir, validated, paths)?)
    }
    /// Bound all four array capacities while lowering; the width array is scratch.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Bound operations/prepared/timing capacities moved into the plan, excluding inputs.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    /// Bound the separately owned input boxes; this term is not included above.
    pub const fn step_input_backing_bound(self) -> PreparedBytes {
        self.inputs
    }
}

pub(super) struct Lowering {
    pub(super) ops: Vec<PlanOp>,
    pub(super) prepared_nodes: Vec<PreparedNode>,
    pub(super) node_timings: Vec<(NodeId, crate::node::NodeTiming)>,
    pub(super) widths: Vec<usize>,
    pub(super) rate: crate::oversampling::InstrumentRate,
    pub(super) inserted: usize,
    states: usize,
    step_limit: PreparationEntries,
}
impl Lowering {
    pub(super) fn new(
        ir: &GraphIr,
        v: &Validated,
        p: &crate::latency::PathLatencies,
    ) -> Result<Self, PreparationStorageError> {
        Self::for_shape(LoweringScheduleShape::for_graph(ir, v, p)?)
    }
    fn for_shape(s: LoweringScheduleShape) -> Result<Self, PreparationStorageError> {
        let _quote = LoweringScheduleStorageQuote::for_shape(s)?;
        Ok(Self {
            ops: STORAGE.reserve(s.operations.get(), "schedule operations")?,
            prepared_nodes: STORAGE.reserve(s.prepared.get(), "schedule prepared records")?,
            node_timings: STORAGE.reserve(s.timings.get(), "schedule timing rows")?,
            widths: STORAGE.reserve(s.widths.get(), "schedule buffer widths")?,
            rate: crate::oversampling::InstrumentRate::Base,
            inserted: 0,
            states: 0,
            step_limit: s.steps,
        })
    }
    pub(super) fn prepare(
        &mut self,
        prepared: PreparedNode,
    ) -> Result<crate::plan::PreparedSlot, PreparationStorageError> {
        let slot = crate::plan::PreparedSlot::new(self.prepared_nodes.len());
        STORAGE.push(
            &mut self.prepared_nodes,
            prepared,
            "schedule prepared records",
        )?;
        Ok(slot)
    }
    pub(super) fn add_timing(
        &mut self,
        row: (NodeId, crate::node::NodeTiming),
    ) -> Result<(), PreparationStorageError> {
        STORAGE.push(&mut self.node_timings, row, "schedule timing rows")
    }
    pub(super) fn record_inserted(&mut self) -> Result<(), PreparationStorageError> {
        let next = add(self.inserted, 1)?;
        if next > self.states {
            return Err(STORAGE.capacity("schedule inserted count"));
        }
        self.inserted = next;
        Ok(())
    }
    fn operation_room(&self) -> Result<(), PreparationStorageError> {
        if self.ops.len() == self.ops.capacity() {
            Err(STORAGE.capacity("schedule operations"))
        } else {
            Ok(())
        }
    }
    pub(super) fn push_op(&mut self, op: PlanOp) -> Result<(), PreparationStorageError> {
        if matches!(&op, PlanOp::Node(_)) {
            return Err(STORAGE.capacity("direct schedule node"));
        }
        STORAGE.push(&mut self.ops, op, "schedule operations")
    }
    pub(super) fn insert_op(
        &mut self,
        at: usize,
        op: PlanOp,
    ) -> Result<(), PreparationStorageError> {
        if matches!(&op, PlanOp::Node(_)) {
            return Err(STORAGE.capacity("direct schedule node"));
        }
        self.operation_room()?;
        if at > self.ops.len() {
            return Err(STORAGE.capacity("schedule operation index"));
        }
        self.ops.insert(at, op);
        Ok(())
    }
    pub(super) fn schedule(
        &mut self,
        descriptor: &NodeDescriptor,
        prepared: crate::plan::PreparedSlot,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        layout: ChannelLayout,
        role: NodeRole,
    ) -> Result<(NodeSlot, BufferSlot), PreparationStorageError> {
        let out = self.reserve_output(layout)?;
        let mut auxiliary = [None; crate::node::kernels::MAX_AUXILIARY_OUTPUTS];
        for (ordinal, port) in descriptor
            .ports
            .iter()
            .filter(|p| p.direction() == crate::validate::PortDirection::Output)
            .skip(1)
            .enumerate()
        {
            *auxiliary
                .get_mut(ordinal)
                .ok_or_else(|| STORAGE.capacity("secondary output count"))? =
                Some(self.reserve_output(port.layout())?);
        }
        let slot = self.schedule_into(descriptor, prepared, inputs, layout, out, role)?;
        if let Some(PlanOp::Node(step)) = self.ops.last_mut() {
            step.set_auxiliary(auxiliary);
        }
        Ok((slot, out))
    }
    pub(super) fn reserve_output(
        &mut self,
        layout: ChannelLayout,
    ) -> Result<BufferSlot, PreparationStorageError> {
        let out = BufferSlot::new(self.widths.len());
        STORAGE.push(
            &mut self.widths,
            mul(
                mul(layout.channels(), QUANTUM_FRAMES as usize)?,
                self.rate.factor(),
            )?,
            "schedule buffer widths",
        )?;
        Ok(out)
    }
    pub(super) fn schedule_into(
        &mut self,
        descriptor: &NodeDescriptor,
        prepared: crate::plan::PreparedSlot,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        layout: ChannelLayout,
        out: BufferSlot,
        role: NodeRole,
    ) -> Result<NodeSlot, PreparationStorageError> {
        self.operation_room()?;
        if self.states == self.step_limit.get() {
            return Err(STORAGE.capacity("schedule state records"));
        }
        let next = add(self.states, 1)?;
        let node = NodeSlot::new(self.states);
        let mut step = NodeStep::new(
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
        .with_role(role);
        step.processing_rate = self.rate;
        STORAGE.push(&mut self.ops, PlanOp::Node(step), "schedule operations")?;
        self.states = next;
        Ok(node)
    }
    pub(super) fn widen(
        &mut self,
        source: BufferSlot,
        layout: ChannelLayout,
        edge: EdgeId,
        conversion: crate::validate::Conversion,
        role: NodeRole,
        warnings: &mut impl warning_storage::Collector,
    ) -> Result<BufferSlot, PreparationStorageError> {
        let copy = node::copy_descriptor();
        let prepared = self.prepare(node::prepare_copy())?;
        let (_, out) = self.schedule(
            &copy,
            prepared,
            crate::node::kernels::pair_inputs(Some(source), None),
            layout,
            role,
        )?;
        self.record_inserted()?;
        warnings.record_warning(CompileWarning::ConversionInserted { edge, conversion });
        Ok(out)
    }
}
#[cfg(test)]
pub(super) mod tests;
