//! Bounded reads of admitted gate and trigger destinations.
use crate::plan::{CompiledPlan, NoteSlot, ParameterSlot};

/// Main gate followed by unique trigger destinations. Positions navigate the
/// admitted magnitude list, not persistent identities or runtime voice indices.
pub(crate) fn gate_at(
    plan: &CompiledPlan,
    note: NoteSlot,
    position: usize,
) -> Option<ParameterSlot> {
    let main = plan.note_targets().get(note.index())?.parameter;
    if position == 0 {
        return Some(main);
    }
    let index = position - 1;
    let magnitudes = plan.note_magnitudes_of(note);
    let magnitude = magnitudes.get(index)?;
    if magnitude.magnitude != crate::node::NoteMagnitude::Trigger || magnitude.parameter == main {
        return None;
    }
    for earlier in magnitudes.get(..index)? {
        if earlier.magnitude == crate::node::NoteMagnitude::Trigger
            && earlier.parameter == magnitude.parameter
        {
            return None;
        }
    }
    Some(magnitude.parameter)
}
pub(crate) fn reaches(plan: &CompiledPlan, note: NoteSlot, group: ParameterSlot) -> bool {
    for index in 0..=plan.note_magnitudes_of(note).len() {
        if gate_at(plan, note, index) == Some(group) {
            return true;
        }
    }
    false
}
