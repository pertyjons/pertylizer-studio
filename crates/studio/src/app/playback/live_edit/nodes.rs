//! Compares the parameters of one graph node.
use super::*;
use perty_project::{identity::NodeId, scripts::ScriptDefinition};

pub(super) fn pv(value: f32) -> Option<ParameterValue> {
    ParameterValue::new(value).ok()
}

pub(super) fn push_if_changed<T: PartialEq + Copy>(
    edits: &mut Vec<Edit>,
    revision: ProjectRevision,
    target: LiveParameterTarget,
    old_field: &mut T,
    new_field: T,
    to_f32: impl FnOnce(T) -> f32,
) {
    if *old_field != new_field
        && let Some(value) = pv(to_f32(new_field))
    {
        *old_field = new_field;
        edits.push(Edit {
            phase: Phase::Committed,
            revision,
            target,
            value,
        });
    }
}

/// Moves new Script values to the old nodes as edits. Any other difference stays, so that the
/// caller's comparison finds it.
pub(super) fn collect_node_edits(
    edits: &mut Vec<Edit>,
    after: &ProjectSnapshot,
    old_nodes: &mut [GraphNode],
    new_nodes: &[GraphNode],
) {
    for (old, new) in old_nodes.iter_mut().zip(new_nodes) {
        if old.id == new.id
            && let (NodeDefinition::Script(l), NodeDefinition::Script(r)) =
                (&mut old.definition, &new.definition)
        {
            script(edits, after, old.id, l, r);
        }
    }
}

/// Same as [`collect_node_edits`] for ordered effect chains; bypass toggles stay unequal so
/// live classification falls back to a plan swap.
pub(super) fn collect_effect_edits(
    edits: &mut Vec<Edit>,
    after: &ProjectSnapshot,
    old_effects: &mut [perty_project::graph::Effect],
    new_effects: &[perty_project::graph::Effect],
) {
    for (old, new) in old_effects.iter_mut().zip(new_effects) {
        if !old.bypassed
            && !new.bypassed
            && old.node.id == new.node.id
            && let (NodeDefinition::Script(l), NodeDefinition::Script(r)) =
                (&mut old.node.definition, &new.node.definition)
        {
            script(edits, after, old.node.id, l, r);
        }
    }
}

/// Takes over every changed Script value or none of them.
fn script(
    edits: &mut Vec<Edit>,
    after: &ProjectSnapshot,
    node: NodeId,
    l: &mut ScriptDefinition,
    r: &ScriptDefinition,
) {
    let revision = after.revision();
    let left_vals: BTreeMap<_, _> = l
        .parameter_state()
        .values()
        .iter()
        .map(|entry| (entry.id, entry.value))
        .collect();
    let right_vals: BTreeMap<_, _> = r
        .parameter_state()
        .values()
        .iter()
        .map(|entry| (entry.id, entry.value))
        .collect();
    // Any removed stored value must revert to its declaration default, so fall back
    // to full compilation rather than leaving the old runtime value playing.
    if !left_vals.keys().all(|id| right_vals.contains_key(id)) {
        return;
    }
    let mut pending = Vec::new();
    let mut valid = true;
    for entry in r.parameter_state().values() {
        if left_vals.get(&entry.id) != Some(&entry.value) {
            let path = format!("/parameters/{}", entry.id.as_u16());
            let in_range = field_value(after, node, &path).is_some_and(|(_, ok)| ok);
            let Some(value) = in_range.then(|| pv(entry.value.as_f32())).flatten() else {
                valid = false;
                break;
            };
            pending.push(Edit {
                phase: Phase::Committed,
                revision,
                target: LiveParameterTarget::NodeField { node, path },
                value,
            });
        }
    }
    if valid
        && !pending.is_empty()
        && let Ok(updated) = l.with_values(r.parameter_state().values().to_vec())
    {
        edits.extend(pending);
        *l = updated;
    }
}
