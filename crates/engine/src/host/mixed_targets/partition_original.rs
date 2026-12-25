//! Frozen pre-bounded partition builder, used only as a semantic oracle.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
pub(super) fn build_partition_original(
    plan: &CompiledPlan,
    compiled_producer: ProducerId,
    live_producer: ProducerId,
    compiled_span: Range,
    live_span: Range,
) -> Result<MixedInstancePartition, MixedTargetError> {
    let roles: BTreeMap<_, _> = plan
        .ops()
        .iter()
        .filter_map(|op| match op {
            PlanOp::Node(step) => Some((step.node(), step.role())),
            _ => None,
        })
        .collect();
    let node_count = plan
        .ops()
        .iter()
        .filter(|op| matches!(op, PlanOp::Node(_)))
        .count();
    if roles.len() != node_count {
        return Err(MixedTargetError::InstancePartition);
    }
    let mut compiled_nodes = BTreeSet::new();
    let mut live_nodes = BTreeSet::new();
    let mut shared_sum_nodes = BTreeSet::new();
    let mut global_nodes = BTreeSet::new();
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
                        compiled_nodes.insert(*node);
                    }
                    (false, true) => {
                        live_nodes.insert(*node);
                    }
                    _ => return Err(MixedTargetError::InstancePartition),
                }
            }
            NodeRole::SharedSum => {
                shared_sum_nodes.insert(*node);
            }
            NodeRole::Global => {
                global_nodes.insert(*node);
            }
            NodeRole::Unclassified => return Err(MixedTargetError::InstancePartition),
        }
    }
    let mut declared_sums = BTreeSet::new();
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
            if roles.get(&node) != Some(&expected) {
                return Err(MixedTargetError::InstancePartition);
            }
            if shared {
                declared_sums.insert(node);
            }
        }
    }
    if shared_sum_nodes != declared_sums {
        return Err(MixedTargetError::InstancePartition);
    }
    let mut compiled_rows = Vec::new();
    let mut live_rows = Vec::new();
    let mut shared_sum_rows = Vec::new();
    let mut global_rows = Vec::new();
    for (index, target) in plan.parameter_targets().iter().enumerate() {
        let row = ParameterRow::new(plan.id(), index);
        if compiled_nodes.contains(&target.node) {
            compiled_rows.push(row);
        } else if live_nodes.contains(&target.node) {
            live_rows.push(row);
        } else if shared_sum_nodes.contains(&target.node) {
            shared_sum_rows.push(row);
        } else if global_nodes.contains(&target.node) {
            global_rows.push(row);
        } else {
            return Err(MixedTargetError::InstancePartition);
        }
    }
    let mut restoration_groups = Vec::new();
    let mut restored_rows = BTreeSet::new();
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
                if compiled_rows.binary_search(&row).is_err() || !restored_rows.insert(row) {
                    return Err(MixedTargetError::InstancePartition);
                }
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
            restoration_groups.push(MixedRestorationGroup {
                parameter: address.slot,
                instances: span,
            });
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
            if compiled_rows.binary_search(&row).is_err() || !restored_rows.insert(row) {
                return Err(MixedTargetError::InstancePartition);
            }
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
        restoration_groups.push(MixedRestorationGroup {
            parameter: address.slot,
            instances: span,
        });
    }
    if restored_rows.len() != compiled_rows.len() {
        return Err(MixedTargetError::InstancePartition);
    }
    restoration_groups.sort_unstable_by_key(|group| group.parameter.index());
    Ok(MixedInstancePartition {
        plan: plan.id(),
        compiled_producer,
        live_producer,
        compiled_span,
        live_span,
        compiled_nodes: compiled_nodes.into_iter().collect(),
        live_nodes: live_nodes.into_iter().collect(),
        shared_sum_nodes: shared_sum_nodes.into_iter().collect(),
        global_nodes: global_nodes.into_iter().collect(),
        compiled_rows,
        live_rows,
        shared_sum_rows,
        global_rows,
        restoration_groups,
    })
}
