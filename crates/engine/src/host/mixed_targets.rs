//! Off-thread target binding for ADR-0075's first mixed-producer prerequisite.
//!
//! This value proves only target separation for one owned plan, fixed compiled stream
//! and live note slot. It does not prepare ingress, activate transport, or permit
//! mixed rendering.

use std::sync::Arc;

use thiserror::Error;

use crate::identity::{INDEX_SPACE, ProducerId, Range};
#[cfg(test)]
use crate::ir::StealingPolicy;
use crate::plan::{
    CompiledPlan, ControlRate, NodeRole, NodeSlot, NoteSlot, ParameterInstanceSpan, ParameterRow,
    ParameterSlot, PlanId, PlanOp, VoiceInstanceIndex,
};
use crate::schedule::{AdmittedCompiledStream, StampPayload, exact::AdmittedExactCompiledStream};
mod input;
pub use input::MixedCompiledInput;
pub(crate) use input::PlacedInputEvent;

/// Why the first target-binding shape cannot be admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MixedTargetError {
    #[error(transparent)]
    Storage(#[from] crate::compile::storage::PreparationStorageError),
    /// The plan does not have exactly one compiled and one live producer with usable ranges.
    #[error("mixed target binding requires one compiled and one live note producer")]
    ProducerShape,
    /// An authored source would be a second claimant on producer custody.
    #[error("mixed target binding does not admit authored sources")]
    AuthoredSource,
    /// Stealing can emit writes beyond the note target expansion.
    #[error("mixed live stealing exceeds the bounded release-group width")]
    Stealing,
    /// The admitted stream or live slot belongs to another plan.
    #[error("mixed target binding contains a foreign plan identity")]
    ForeignPlan,
    /// A compiled writer outside note gate and magnitude expansion is unaccounted for.
    #[error("compiled event {event_index} writes outside note targets")]
    UnsupportedCompiledWriter {
        /// Position in the admitted compiled stream.
        event_index: usize,
    },
    /// A note slot or its parameter expansion cannot be mapped to a node instance.
    #[error("note slot {slot:?} has an unrepresentable target")]
    UnrepresentableTarget {
        /// The note slot being expanded.
        slot: NoteSlot,
    },
    /// Both producers can write the same node instance.
    #[error("both note producers can write node instance {node:?}")]
    SharedNode {
        /// The overlapping node instance.
        node: NodeSlot,
    },
    /// The plan's voice groups, parameter rows and admitted identity spans disagree.
    #[error("mixed voice instance partition cannot represent the admitted plan")]
    InstancePartition,
    /// A note destination is outside the producer's instance-local rows.
    #[error("note destination row {row:?} is outside its producer's instance partition")]
    DestinationOutsidePartition {
        /// The gate or magnitude destination that could not be owned.
        row: ParameterRow,
    },
    /// A sample-positioned controller needs a timed two-layer restore before binding.
    #[error("sample-positioned controller group {slot:?} cannot be restored")]
    SampleController {
        /// The addressable controller group that cannot be restored yet.
        slot: ParameterSlot,
    },
    /// A live controller route names no quantum-rate global MIDI CC source of this plan,
    /// reads another controller number than its source declares, or repeats a cell.
    #[error("live controller route {slot:?} is not a distinct global MIDI CC source here")]
    ControllerRoute {
        /// The controller source the route named.
        slot: ParameterSlot,
    },
}

/// One cell a mixed owner's live control changes write: a MIDI controller number on one
/// channel, or on any channel (omni), and the plan's controller source holding its value.
///
/// A control change on channel `c` for controller `n` writes at most two cells: `(n, c)`
/// and `(n, omni)`. The route names the bound plan's slot; a successor plan carries its
/// own routes. `seed` is the value a freshly prepared owner starts the source at instead
/// of its declared resting value, written cold before the owner renders.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct MixedControllerRoute {
    controller: crate::controller::MidiCcNumber,
    channel: Option<crate::quantities::MidiChannel>,
    /// The sort and lookup key: controller number, then channel with omni as zero.
    pub(crate) cell: [u8; 2],
    pub(crate) slot: crate::controller::ControllerSlot,
    seed: Option<crate::quantities::NormalizedValue>,
}

impl MixedControllerRoute {
    /// The cell `(controller, channel)` held by `slot`; `None` is omni.
    pub const fn new(
        controller: crate::controller::MidiCcNumber,
        channel: Option<crate::quantities::MidiChannel>,
        slot: crate::controller::ControllerSlot,
    ) -> Self {
        Self {
            controller,
            channel,
            cell: [
                controller.as_u8(),
                match channel {
                    Some(channel) => channel.as_u8(),
                    None => 0,
                },
            ],
            slot,
            seed: None,
        }
    }

    /// The same route, starting its source at `value` when an owner is prepared with it.
    pub const fn seeded(self, value: crate::quantities::NormalizedValue) -> Self {
        Self {
            seed: Some(value),
            ..self
        }
    }

    /// The controller number.
    pub const fn controller(self) -> crate::controller::MidiCcNumber {
        self.controller
    }

    /// The channel, or `None` for omni.
    pub const fn channel(self) -> Option<crate::quantities::MidiChannel> {
        self.channel
    }

    /// The bound plan's controller source.
    pub const fn slot(self) -> crate::controller::ControllerSlot {
        self.slot
    }

    /// The value a prepared owner starts the source at, if any.
    pub const fn seed(self) -> Option<crate::quantities::NormalizedValue> {
        self.seed
    }

    /// The sort and lookup key: controller number, then channel with omni as zero.
    pub(crate) const fn key(self) -> [u8; 2] {
        self.cell
    }
}

/// The local node instances and rows each producer can address in one immutable plan.
///
/// Shared voice-sum steps and global nodes stay separate. This partition does not classify
/// influence from a global source into a local instance, and grants no mixed rendering or
/// activation.
#[derive(Debug)]
#[must_use]
pub struct MixedInstancePartition {
    plan: PlanId,
    compiled_producer: ProducerId,
    live_producer: ProducerId,
    compiled_span: Range,
    live_span: Range,
    compiled_nodes: Vec<NodeSlot>,
    live_nodes: Vec<NodeSlot>,
    shared_sum_nodes: Vec<NodeSlot>,
    global_nodes: Vec<NodeSlot>,
    compiled_rows: Vec<ParameterRow>,
    live_rows: Vec<ParameterRow>,
    shared_sum_rows: Vec<ParameterRow>,
    global_rows: Vec<ParameterRow>,
    restoration_groups: Vec<MixedRestorationGroup>,
}

/// One addressable group and the compiled producer's checked instance span in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MixedRestorationGroup {
    parameter: ParameterSlot,
    instances: ParameterInstanceSpan,
}

impl MixedRestorationGroup {
    /// The group's first parameter row.
    pub const fn parameter(self) -> ParameterSlot {
        self.parameter
    }

    /// The compiled producer's relative instance span within that group.
    pub const fn instances(self) -> ParameterInstanceSpan {
        self.instances
    }
}

impl MixedInstancePartition {
    /// The plan whose nodes and parameter rows are partitioned.
    pub const fn plan_id(&self) -> PlanId {
        self.plan
    }

    /// The compiled producer whose identity span selects local instances.
    pub const fn compiled_producer(&self) -> ProducerId {
        self.compiled_producer
    }

    /// The live producer whose identity span selects local instances.
    pub const fn live_producer(&self) -> ProducerId {
        self.live_producer
    }

    /// Every local node instance selected by the compiled span, including rowless steps.
    pub fn compiled_nodes(&self) -> &[NodeSlot] {
        &self.compiled_nodes
    }

    /// Every local node instance selected by the live span, including rowless steps.
    pub fn live_nodes(&self) -> &[NodeSlot] {
        &self.live_nodes
    }

    /// Voice-sum steps that write one output shared by both producers.
    pub fn shared_sum_nodes(&self) -> &[NodeSlot] {
        &self.shared_sum_nodes
    }

    /// Nodes outside the voice instance groups.
    pub fn global_nodes(&self) -> &[NodeSlot] {
        &self.global_nodes
    }

    /// All parameter rows on compiled local node instances.
    pub fn compiled_rows(&self) -> &[ParameterRow] {
        &self.compiled_rows
    }

    /// All parameter rows on live local node instances.
    pub fn live_rows(&self) -> &[ParameterRow] {
        &self.live_rows
    }

    /// Parameter rows on shared voice-sum steps, if a future lowering creates any.
    pub fn shared_sum_rows(&self) -> &[ParameterRow] {
        &self.shared_sum_rows
    }

    /// Parameter rows on nodes outside the voice instance groups.
    pub fn global_rows(&self) -> &[ParameterRow] {
        &self.global_rows
    }

    /// Every addressable group whose compiled rows need scoped restoration.
    /// Each group appears once. Plan admission bounds this batch's event count;
    /// payload, timed fanout and the combined Session charge still need measurement.
    pub fn restoration_groups(&self) -> &[MixedRestorationGroup] {
        &self.restoration_groups
    }

    pub(crate) const fn spans(&self) -> (Range, Range) {
        (self.compiled_span, self.live_span)
    }
}

/// Named transfer of the bound values into their two range owners.
pub(crate) struct MixedTargetParts {
    pub(crate) plan: Arc<CompiledPlan>,
    pub(crate) stream: MixedCompiledInput,
    pub(crate) live_slot: NoteSlot,
    pub(crate) compiled_slots: Vec<NoteSlot>,
    pub(crate) partition: Arc<MixedInstancePartition>,
    #[cfg_attr(
        not(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        )),
        allow(dead_code, reason = "only the mixed ingress owner reads live cells")
    )]
    pub(crate) controllers: Arc<[MixedControllerRoute]>,
}

/// A refused binding returns its plan, stream and live slot for a corrected retry.
#[derive(Debug, Error)]
#[error("{reason}")]
pub struct MixedTargetFailure {
    reason: MixedTargetError,
    plan: CompiledPlan,
    stream: MixedCompiledInput,
    live_slot: NoteSlot,
}

impl MixedTargetFailure {
    /// The validation rule that refused the binding.
    pub const fn reason(&self) -> MixedTargetError {
        self.reason
    }

    /// Recover every input the failed admission took.
    pub fn into_inputs(self: Box<Self>) -> (CompiledPlan, MixedCompiledInput, NoteSlot) {
        let failure = *self;
        (failure.plan, failure.stream, failure.live_slot)
    }
}

/// A fixed plan, compiled stream and live note slot with disjoint playable node instances.
///
/// Construct off the audio thread. The underlying mixed-ingress and activation refusals
/// remain in force; this artifact grants no runtime access by itself.
#[derive(Debug)]
#[must_use]
pub struct MixedTargetAdmission {
    plan: Arc<CompiledPlan>,
    stream: MixedCompiledInput,
    live_slot: NoteSlot,
    live_producer: ProducerId,
    compiled_span: Range,
    live_span: Range,
    compiled_slots: Vec<NoteSlot>,
    partition: Arc<MixedInstancePartition>,
    /// Sorted by cell; empty unless [`Self::admit_with_controllers`] bound live cells.
    controllers: Arc<[MixedControllerRoute]>,
}

impl MixedTargetAdmission {
    /// Bind every note writer in the owned plan and compiled stream to the live note slot.
    pub fn admit(
        plan: CompiledPlan,
        stream: AdmittedCompiledStream,
        live_slot: NoteSlot,
    ) -> Result<Self, Box<MixedTargetFailure>> {
        Self::admit_with_controllers(plan, stream, live_slot, Vec::new())
    }

    /// Bind an exact source without losing same-key occurrence pairing.
    pub fn admit_exact(
        plan: CompiledPlan,
        stream: AdmittedExactCompiledStream,
        live_slot: NoteSlot,
    ) -> Result<Self, Box<MixedTargetFailure>> {
        Self::admit_exact_with_controllers(plan, stream, live_slot, Vec::new())
    }

    /// Bind keyed input and distinct quantum-rate global MIDI CC routes.
    pub fn admit_with_controllers(
        plan: CompiledPlan,
        stream: AdmittedCompiledStream,
        live_slot: NoteSlot,
        controllers: Vec<MixedControllerRoute>,
    ) -> Result<Self, Box<MixedTargetFailure>> {
        Self::admit_input(
            plan,
            MixedCompiledInput::Keyed(stream),
            live_slot,
            controllers,
        )
    }

    /// Bind exact input and the same checked live controller routes.
    pub fn admit_exact_with_controllers(
        plan: CompiledPlan,
        stream: AdmittedExactCompiledStream,
        live_slot: NoteSlot,
        controllers: Vec<MixedControllerRoute>,
    ) -> Result<Self, Box<MixedTargetFailure>> {
        Self::admit_input(
            plan,
            MixedCompiledInput::Exact(stream),
            live_slot,
            controllers,
        )
    }

    fn admit_input(
        plan: CompiledPlan,
        stream: MixedCompiledInput,
        live_slot: NoteSlot,
        mut controllers: Vec<MixedControllerRoute>,
    ) -> Result<Self, Box<MixedTargetFailure>> {
        let checked: Result<_, MixedTargetError> = (|| {
            if stream.plan() != plan.id() || live_slot.plan() != plan.id() {
                return Err(MixedTargetError::ForeignPlan);
            }
            if !plan.authored_sources().is_empty() {
                return Err(MixedTargetError::AuthoredSource);
            }
            let ranges = plan.note_producer_ranges();
            let compiled = plan.compiled_note_producer();
            if ranges.len() != 2
                || ranges.iter().any(|range| range.get() == 0)
                || !matches!(compiled, Some(id) if id.as_u16() < 2)
            {
                return Err(MixedTargetError::ProducerShape);
            }
            let compiled = compiled.ok_or(MixedTargetError::ProducerShape)?;
            let live_index = 1 - compiled.as_u16();
            if plan.stealing().steals()
                && ranges[usize::from(live_index)].get() as usize
                    > crate::ingress::RELEASE_GROUP_CAPACITY
            {
                return Err(MixedTargetError::Stealing);
            }
            let live_producer = ProducerId::new(live_index);
            let compiled_start = if compiled.as_u16() == 0 {
                0
            } else {
                ranges[0].get()
            };
            let live_start = if live_index == 0 { 0 } else { ranges[0].get() };
            let compiled_end = compiled_start
                .checked_add(ranges[usize::from(compiled.as_u16())].get())
                .ok_or(MixedTargetError::ProducerShape)?;
            let live_end = live_start
                .checked_add(ranges[usize::from(live_index)].get())
                .ok_or(MixedTargetError::ProducerShape)?;
            if compiled_end > INDEX_SPACE || live_end > INDEX_SPACE {
                return Err(MixedTargetError::ProducerShape);
            }
            let compiled_span = Range::checked(compiled_start, compiled_end - compiled_start)
                .ok_or(MixedTargetError::ProducerShape)?;
            let live_span = Range::checked(live_start, live_end - live_start)
                .ok_or(MixedTargetError::ProducerShape)?;
            let quote = MixedTargetStorageQuote::for_input(&plan, &stream, &controllers)?;
            let store = storage::CONTEXT;
            let partition =
                build_partition(&plan, compiled, live_producer, compiled_span, live_span)?;

            let mut compiled_slots = store.reserve(quote.slots(), "compiled binding slots")?;
            let mut invalid_slot: Option<NoteSlot> = None;
            for (event_index, event) in stream.events().iter().enumerate() {
                match event.payload() {
                    StampPayload::NoteOn { note, .. }
                    | StampPayload::NoteOff { note }
                    | StampPayload::Expression { note, .. }
                    | StampPayload::Bend { note, .. } => {
                        if note.slot.plan() != plan.id()
                            || note.slot.index() >= plan.note_targets().len()
                        {
                            // Keep the first invalid slot in sorted expansion order, but
                            // finish scanning: a later unsupported writer still wins.
                            invalid_slot =
                                Some(invalid_slot.map_or(note.slot, |old| old.min(note.slot)));
                        } else {
                            storage::insert_unique(
                                &mut compiled_slots,
                                note.slot,
                                "compiled binding slots",
                            )?;
                        }
                    }
                    StampPayload::CrossingGate(_)
                    | StampPayload::Controller(_)
                    | StampPayload::SetParameter { .. } => {
                        return Err(MixedTargetError::UnsupportedCompiledWriter { event_index });
                    }
                }
            }

            let mut compiled_nodes = store.reserve(quote.nodes(), "compiled binding nodes")?;
            let mut compiled_rows = store.reserve(quote.rows(), "compiled binding rows")?;
            for slot in compiled_slots.iter().copied() {
                if let Some(invalid) = invalid_slot.filter(|invalid| *invalid < slot) {
                    return Err(MixedTargetError::UnrepresentableTarget { slot: invalid });
                }
                expand_slot(
                    &plan,
                    slot,
                    compiled_span,
                    &mut compiled_nodes,
                    &mut compiled_rows,
                )?;
            }
            if let Some(slot) = invalid_slot {
                return Err(MixedTargetError::UnrepresentableTarget { slot });
            }
            let mut live_nodes = store.reserve(quote.nodes(), "live binding nodes")?;
            let mut live_rows = store.reserve(quote.rows(), "live binding rows")?;
            expand_slot(&plan, live_slot, live_span, &mut live_nodes, &mut live_rows)?;
            if let Some(node) = compiled_nodes
                .iter()
                .find(|node| live_nodes.binary_search(node).is_ok())
                .copied()
            {
                return Err(MixedTargetError::SharedNode { node });
            }
            if let Some(row) = compiled_rows
                .iter()
                .find(|row| partition.compiled_rows.binary_search(row).is_err())
            {
                return Err(MixedTargetError::DestinationOutsidePartition { row: *row });
            }
            if let Some(row) = live_rows
                .iter()
                .find(|row| partition.live_rows.binary_search(row).is_err())
            {
                return Err(MixedTargetError::DestinationOutsidePartition { row: *row });
            }
            storage::sort_controllers(&mut controllers)?;
            for (index, route) in controllers.iter().enumerate() {
                let slot = route.slot().parameter();
                let refused = MixedTargetError::ControllerRoute { slot };
                let repeated = index
                    .checked_sub(1)
                    .and_then(|previous| controllers.get(previous))
                    .is_some_and(|previous| previous.key() == route.key());
                let quantum = plan
                    .parameter_targets()
                    .get(slot.index())
                    .is_some_and(|target| {
                        target.controller && matches!(target.rate, ControlRate::Quantum)
                    });
                let row = ParameterRow::new(plan.id(), slot.index());
                if slot.plan() != plan.id()
                    || repeated
                    || !quantum
                    || route.slot().kind()
                        != crate::controller::ControllerKind::MidiCc(route.controller())
                    || partition.global_rows.binary_search(&row).is_err()
                {
                    return Err(refused);
                }
            }

            Ok((
                live_producer,
                compiled_span,
                live_span,
                compiled_slots,
                partition,
            ))
        })();
        let (live_producer, compiled_span, live_span, compiled_slots, partition) = match checked {
            Ok(bound) => bound,
            Err(reason) => {
                return Err(Box::new(MixedTargetFailure {
                    reason,
                    plan,
                    stream,
                    live_slot,
                }));
            }
        };
        Ok(Self {
            plan: Arc::new(plan),
            stream,
            live_slot,
            live_producer,
            compiled_span,
            live_span,
            compiled_slots,
            partition: Arc::new(partition),
            controllers: controllers.into(),
        })
    }

    /// The exact immutable plan whose target expansions were checked.
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }

    pub(crate) const fn plan_arc(&self) -> &Arc<CompiledPlan> {
        &self.plan
    }

    pub(crate) const fn spans(&self) -> (Range, Range) {
        (self.compiled_span, self.live_span)
    }

    /// The exact compiled stream that was checked.
    pub fn stream(&self) -> &MixedCompiledInput {
        &self.stream
    }

    /// The only live note slot that was checked.
    pub const fn live_slot(&self) -> NoteSlot {
        self.live_slot
    }

    /// The producer whose identity range the bound live slot occupies.
    pub const fn live_producer(&self) -> ProducerId {
        self.live_producer
    }

    /// Every note slot reached by the fixed compiled stream.
    pub fn compiled_slots(&self) -> &[NoteSlot] {
        &self.compiled_slots
    }

    /// The local instance and row partition derived from this bound plan.
    pub fn instance_partition(&self) -> &MixedInstancePartition {
        &self.partition
    }

    pub(crate) const fn partition_arc(&self) -> &Arc<MixedInstancePartition> {
        &self.partition
    }

    /// The live controller cells bound with this plan, sorted by cell.
    pub fn controllers(&self) -> &[MixedControllerRoute] {
        &self.controllers
    }

    /// Corrupt one bound row for a renderer refusal test before the partition is shared.
    #[cfg(test)]
    pub(crate) fn omit_compiled_row_for_test(&mut self, row: ParameterRow) -> bool {
        let Some(partition) = Arc::get_mut(&mut self.partition) else {
            return false;
        };
        let Ok(index) = partition.compiled_rows.binary_search(&row) else {
            return false;
        };
        partition.compiled_rows.remove(index) == row
    }

    /// Move the checked values into the split stream constructor exactly once.
    pub(crate) fn into_parts(self) -> MixedTargetParts {
        MixedTargetParts {
            plan: self.plan,
            stream: self.stream,
            live_slot: self.live_slot,
            compiled_slots: self.compiled_slots,
            partition: self.partition,
            controllers: self.controllers,
        }
    }
}

fn build_partition(
    plan: &CompiledPlan,
    compiled_producer: ProducerId,
    live_producer: ProducerId,
    compiled_span: Range,
    live_span: Range,
) -> Result<MixedInstancePartition, MixedTargetError> {
    let quote = MixedPartitionStorageQuote::for_plan(plan)?;
    let store = storage::CONTEXT;
    let mut roles = store.reserve(quote.nodes(), "partition roles")?;
    for op in plan.ops() {
        if let PlanOp::Node(step) = op {
            store.push(&mut roles, (step.node(), step.role()), "partition roles")?;
        }
    }
    roles.sort_unstable_by_key(|(node, _)| *node);
    if roles.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(MixedTargetError::InstancePartition);
    }
    let mut compiled_nodes = store.reserve(quote.nodes(), "compiled partition nodes")?;
    let mut live_nodes = store.reserve(quote.nodes(), "live partition nodes")?;
    let mut shared_sum_nodes = store.reserve(quote.nodes(), "sum partition nodes")?;
    let mut global_nodes = store.reserve(quote.nodes(), "global partition nodes")?;
    let voices = usize::try_from(plan.voice_instances().get())
        .map_err(|_| MixedTargetError::InstancePartition)?;
    for (node, role) in &roles {
        match role {
            NodeRole::Local(index) => {
                if index.as_usize() >= voices {
                    return Err(MixedTargetError::InstancePartition);
                }
                let identity = u16::try_from(index.as_usize())
                    .map_err(|_| MixedTargetError::InstancePartition)?;
                match (
                    compiled_span.contains(identity),
                    live_span.contains(identity),
                ) {
                    (true, false) => {
                        store.push(&mut compiled_nodes, *node, "compiled partition nodes")?;
                    }
                    (false, true) => {
                        store.push(&mut live_nodes, *node, "live partition nodes")?;
                    }
                    _ => return Err(MixedTargetError::InstancePartition),
                }
            }
            NodeRole::SharedSum => {
                store.push(&mut shared_sum_nodes, *node, "sum partition nodes")?;
            }
            NodeRole::Global => {
                store.push(&mut global_nodes, *node, "global partition nodes")?;
            }
            NodeRole::Unclassified => return Err(MixedTargetError::InstancePartition),
        }
    }
    let mut declared_sums = store.reserve(quote.nodes(), "declared partition sums")?;
    for _ in 0..quote.nodes() {
        store.push(&mut declared_sums, false, "declared partition sums")?;
    }
    for (position, first) in plan.instance_groups().iter().enumerate() {
        let shared = plan.sum_groups().contains(first);
        let group_len = plan.instance_group_len(position);
        for index in 0..group_len {
            let node = NodeSlot::new(
                first
                    .index()
                    .checked_add(index)
                    .ok_or(MixedTargetError::InstancePartition)?,
            );
            let expected = if shared {
                NodeRole::SharedSum
            } else {
                let local = crate::plan::LocalVoiceIndex::new(
                    u16::try_from(index).map_err(|_| MixedTargetError::InstancePartition)?,
                );
                let logical = plan
                    .instance_group_logical_voice(position, local)
                    .unwrap_or(index);
                NodeRole::Local(VoiceInstanceIndex::measured(logical))
            };
            let role_index = roles
                .binary_search_by_key(&node, |(node, _)| *node)
                .map_err(|_| MixedTargetError::InstancePartition)?;
            let role = roles.get(role_index).map(|(_, role)| *role);
            if role != Some(expected) {
                return Err(MixedTargetError::InstancePartition);
            }
            if shared {
                *declared_sums
                    .get_mut(role_index)
                    .ok_or(MixedTargetError::InstancePartition)? = true;
            }
        }
    }
    if roles
        .iter()
        .zip(&declared_sums)
        .any(|((_, role), declared)| (*role == NodeRole::SharedSum) != *declared)
    {
        return Err(MixedTargetError::InstancePartition);
    }
    let mut compiled_rows = store.reserve(quote.rows(), "compiled partition rows")?;
    let mut live_rows = store.reserve(quote.rows(), "live partition rows")?;
    let mut shared_sum_rows = store.reserve(quote.rows(), "sum partition rows")?;
    let mut global_rows = store.reserve(quote.rows(), "global partition rows")?;
    for (index, target) in plan.parameter_targets().iter().enumerate() {
        let row = ParameterRow::new(plan.id(), index);
        if compiled_nodes.binary_search(&target.node).is_ok() {
            store.push(&mut compiled_rows, row, "compiled partition rows")?;
        } else if live_nodes.binary_search(&target.node).is_ok() {
            store.push(&mut live_rows, row, "live partition rows")?;
        } else if shared_sum_nodes.binary_search(&target.node).is_ok() {
            store.push(&mut shared_sum_rows, row, "sum partition rows")?;
        } else if global_nodes.binary_search(&target.node).is_ok() {
            store.push(&mut global_rows, row, "global partition rows")?;
        } else {
            return Err(MixedTargetError::InstancePartition);
        }
    }
    let mut restoration_groups = store.reserve(quote.groups(), "partition restoration groups")?;
    let mut restored_rows = store.reserve(quote.rows(), "restored partition rows")?;
    for _ in 0..quote.rows() {
        store.push(&mut restored_rows, false, "restored partition rows")?;
    }
    let mut restored_count = 0usize;
    let compiled_indices = compiled_span.indices();
    for address in plan.parameter_addresses() {
        let target = plan
            .parameter_targets()
            .get(address.slot.index())
            .ok_or(MixedTargetError::InstancePartition)?;
        if let Some(group) = target.voice_group {
            if target.controller && matches!(target.rate, ControlRate::Sample) {
                return Err(MixedTargetError::SampleController { slot: address.slot });
            }
            let mut first_local: Option<u32> = None;
            let mut local_count = 0_u32;
            for global in compiled_indices.clone() {
                let Some(entry) = plan.voice_identity_entry(global as usize) else {
                    return Err(MixedTargetError::InstancePartition);
                };
                if entry.group() != group {
                    continue;
                }
                let local = entry.local().as_u32();
                match first_local {
                    None => {
                        first_local = Some(local);
                        local_count = 1;
                    }
                    Some(start) if local == start.saturating_add(local_count) => {
                        local_count = local_count
                            .checked_add(1)
                            .ok_or(MixedTargetError::InstancePartition)?;
                    }
                    Some(_) => return Err(MixedTargetError::InstancePartition),
                }
            }
            let Some(start) = first_local else {
                continue;
            };
            let span = ParameterInstanceSpan::checked(start, local_count, target.instances)
                .ok_or(MixedTargetError::InstancePartition)?;
            for local in span.indices() {
                let row_index = address
                    .slot
                    .index()
                    .checked_add(local as usize)
                    .ok_or(MixedTargetError::InstancePartition)?;
                let row = ParameterRow::new(plan.id(), row_index);
                if compiled_rows.binary_search(&row).is_err() {
                    return Err(MixedTargetError::InstancePartition);
                }
                let restored = restored_rows
                    .get_mut(row.index())
                    .ok_or(MixedTargetError::InstancePartition)?;
                if *restored {
                    return Err(MixedTargetError::InstancePartition);
                }
                *restored = true;
                restored_count += 1;
            }
            for global in live_span.indices() {
                let Some(entry) = plan.voice_identity_entry(global as usize) else {
                    return Err(MixedTargetError::InstancePartition);
                };
                if entry.group() != group {
                    continue;
                }
                let row_index = address
                    .slot
                    .index()
                    .checked_add(entry.local().as_usize())
                    .ok_or(MixedTargetError::InstancePartition)?;
                let row = ParameterRow::new(plan.id(), row_index);
                if live_rows.binary_search(&row).is_err() {
                    return Err(MixedTargetError::InstancePartition);
                }
            }
            store.push(
                &mut restoration_groups,
                MixedRestorationGroup {
                    parameter: address.slot,
                    instances: span,
                },
                "partition restoration groups",
            )?;
            continue;
        }
        if target.instances != plan.voice_instances() {
            continue;
        }
        if target.controller && matches!(target.rate, ControlRate::Sample) {
            return Err(MixedTargetError::SampleController { slot: address.slot });
        }
        let span = ParameterInstanceSpan::checked(
            compiled_indices.start,
            compiled_indices.end - compiled_indices.start,
            target.instances,
        )
        .ok_or(MixedTargetError::InstancePartition)?;
        let first_index =
            u16::try_from(span.first()).map_err(|_| MixedTargetError::InstancePartition)?;
        let first_row = plan
            .parameter_row_for_identity(address.slot, first_index)
            .ok_or(MixedTargetError::InstancePartition)?;
        if compiled_rows.binary_search(&first_row).is_err() {
            continue;
        }
        for index in span.indices() {
            let index = u16::try_from(index).map_err(|_| MixedTargetError::InstancePartition)?;
            let row = plan
                .parameter_row_for_identity(address.slot, index)
                .ok_or(MixedTargetError::InstancePartition)?;
            if compiled_rows.binary_search(&row).is_err() {
                return Err(MixedTargetError::InstancePartition);
            }
            let restored = restored_rows
                .get_mut(row.index())
                .ok_or(MixedTargetError::InstancePartition)?;
            if *restored {
                return Err(MixedTargetError::InstancePartition);
            }
            *restored = true;
            restored_count += 1;
        }
        for index in live_span.indices() {
            let index = u16::try_from(index).map_err(|_| MixedTargetError::InstancePartition)?;
            let row = plan
                .parameter_row_for_identity(address.slot, index)
                .ok_or(MixedTargetError::InstancePartition)?;
            if live_rows.binary_search(&row).is_err() {
                return Err(MixedTargetError::InstancePartition);
            }
        }
        store.push(
            &mut restoration_groups,
            MixedRestorationGroup {
                parameter: address.slot,
                instances: span,
            },
            "partition restoration groups",
        )?;
    }
    if restored_count != compiled_rows.len() {
        return Err(MixedTargetError::InstancePartition);
    }
    restoration_groups.sort_unstable_by_key(|group| group.parameter.index());
    Ok(MixedInstancePartition {
        plan: plan.id(),
        compiled_producer,
        live_producer,
        compiled_span,
        live_span,
        compiled_nodes,
        live_nodes,
        shared_sum_nodes,
        global_nodes,
        compiled_rows,
        live_rows,
        shared_sum_rows,
        global_rows,
        restoration_groups,
    })
}

fn expand_slot(
    plan: &CompiledPlan,
    slot: NoteSlot,
    range: Range,
    nodes: &mut Vec<NodeSlot>,
    rows: &mut Vec<ParameterRow>,
) -> Result<(), MixedTargetError> {
    let invalid = || MixedTargetError::UnrepresentableTarget { slot };
    let target = plan.note_targets().get(slot.index()).ok_or_else(invalid)?;
    if slot.plan() != plan.id() {
        return Err(invalid());
    }
    expand_parameter(
        plan,
        slot,
        target.parameter,
        target.node,
        range,
        nodes,
        rows,
    )?;
    let magnitudes = plan.note_magnitudes_of(slot);
    if magnitudes.len() != target.magnitudes.len() {
        return Err(invalid());
    }
    for magnitude in magnitudes {
        expand_parameter(
            plan,
            slot,
            magnitude.parameter,
            magnitude.node,
            range,
            nodes,
            rows,
        )?;
    }
    Ok(())
}

fn expand_parameter(
    plan: &CompiledPlan,
    slot: NoteSlot,
    parameter: ParameterSlot,
    first_node: NodeSlot,
    range: Range,
    nodes: &mut Vec<NodeSlot>,
    rows: &mut Vec<ParameterRow>,
) -> Result<(), MixedTargetError> {
    let invalid = || MixedTargetError::UnrepresentableTarget { slot };
    if parameter.plan() != plan.id() {
        return Err(invalid());
    }
    let first = plan
        .parameter_targets()
        .get(parameter.index())
        .ok_or_else(invalid)?;
    if first.node != first_node {
        return Err(invalid());
    }
    let instances = usize::try_from(first.instances.get()).map_err(|_| invalid())?;
    if instances == 0 {
        return Err(invalid());
    }
    for index in range.indices() {
        if let Some(group) = first.voice_group {
            let entry = plan
                .voice_identity_entry(index as usize)
                .ok_or_else(invalid)?;
            if entry.group() != group {
                continue;
            }
        }
        let identity = u16::try_from(index).map_err(|_| invalid())?;
        let row = plan
            .parameter_row_for_identity(parameter, identity)
            .ok_or_else(invalid)?;
        let actual = plan
            .parameter_targets()
            .get(row.index())
            .ok_or_else(invalid)?;
        if actual.control != first.control || actual.instances != first.instances {
            return Err(invalid());
        }
        storage::insert_unique(nodes, actual.node, "expanded binding nodes")?;
        storage::insert_unique(rows, row, "expanded binding rows")?;
    }
    Ok(())
}

#[cfg(feature = "mixed-transfer-rehearsal")]
mod hot;

#[cfg(feature = "mixed-transfer-rehearsal")]
impl MixedTargetAdmission {
    /// Additional owned metadata, excluding immutable plan and renderer geometry.
    pub(crate) fn owned_heap_bytes(&self) -> Option<crate::quantities::PreparedBytes> {
        let bytes = self
            .target_metadata_backing_bytes()
            .ok()?
            .get()
            .checked_add(self.stream.owned_heap_bytes()?.get())?;
        Some(crate::quantities::PreparedBytes::measured(bytes))
    }
}

mod storage;
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
pub(crate) use storage::controller_view_bytes as storage_controller_view_bytes;
pub use storage::{MixedPartitionStorageQuote, MixedTargetStorageQuote};
#[cfg(test)]
mod partition_original;
#[cfg(test)]
mod partition_storage_tests;

#[cfg(test)]
mod admission_original;
#[cfg(test)]
mod admission_storage_tests;

#[cfg(test)]
pub(crate) use admission_storage_tests::{
    controller_plan as storage_controller_plan, routes as storage_controller_routes,
};
