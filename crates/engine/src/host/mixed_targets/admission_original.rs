//! Frozen outer admission, before bounded target scratch. Partition builder is shared.
use super::*;
use std::collections::BTreeSet;
impl MixedTargetAdmission {
    pub(super) fn admit_input_original(
        plan: CompiledPlan,
        stream: MixedCompiledInput,
        live_slot: NoteSlot,
        mut controllers: Vec<MixedControllerRoute>,
    ) -> Result<Self, Box<MixedTargetFailure>> {
        let checked: Result<_, MixedTargetError> = (|| {
            if stream.plan() != plan.id() || live_slot.plan() != plan.id() {
                return Err(MixedTargetError::ForeignPlan);
            }
            if plan.stealing() != StealingPolicy::None {
                return Err(MixedTargetError::Stealing);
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
            let partition =
                build_partition(&plan, compiled, live_producer, compiled_span, live_span)?;

            let mut compiled_slots = BTreeSet::new();
            for (event_index, event) in stream.events().iter().enumerate() {
                match event.payload() {
                    StampPayload::NoteOn { note, .. }
                    | StampPayload::NoteOff { note }
                    | StampPayload::Expression { note, .. }
                    | StampPayload::Bend { note, .. } => {
                        compiled_slots.insert(note.slot);
                    }
                    StampPayload::CrossingGate(_)
                    | StampPayload::Controller(_)
                    | StampPayload::SetParameter { .. } => {
                        return Err(MixedTargetError::UnsupportedCompiledWriter { event_index });
                    }
                }
            }

            let mut compiled_nodes = BTreeSet::new();
            let mut compiled_rows = BTreeSet::new();
            for slot in compiled_slots.iter().copied() {
                expand_slot_original(
                    &plan,
                    slot,
                    compiled_span,
                    &mut compiled_nodes,
                    &mut compiled_rows,
                )?;
            }
            let mut live_nodes = BTreeSet::new();
            let mut live_rows = BTreeSet::new();
            expand_slot_original(&plan, live_slot, live_span, &mut live_nodes, &mut live_rows)?;
            if let Some(node) = compiled_nodes.intersection(&live_nodes).next().copied() {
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
            controllers.sort_by_key(|route| route.key());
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
                compiled_slots.into_iter().collect(),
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
}
fn expand_slot_original(
    plan: &CompiledPlan,
    slot: NoteSlot,
    range: Range,
    nodes: &mut BTreeSet<NodeSlot>,
    rows: &mut BTreeSet<ParameterRow>,
) -> Result<(), MixedTargetError> {
    let invalid = || MixedTargetError::UnrepresentableTarget { slot };
    let target = plan.note_targets().get(slot.index()).ok_or_else(invalid)?;
    if slot.plan() != plan.id() {
        return Err(invalid());
    }
    expand_parameter_original(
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
        expand_parameter_original(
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

fn expand_parameter_original(
    plan: &CompiledPlan,
    slot: NoteSlot,
    parameter: ParameterSlot,
    first_node: NodeSlot,
    range: Range,
    nodes: &mut BTreeSet<NodeSlot>,
    rows: &mut BTreeSet<ParameterRow>,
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
        nodes.insert(actual.node);
        rows.insert(row);
    }
    Ok(())
}
