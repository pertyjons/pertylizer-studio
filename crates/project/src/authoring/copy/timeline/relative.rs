//! Relative sources contain owned slots, never accidental concrete track context.

use super::{CopyContext, CopyModelBindings, CopyModelError, owned};
use crate::{
    notes::{Note, NoteExpression, NoteGlide, Ornament, Vibrato},
    patterns::Pattern,
    timeline::{AutomationClip, ClipLane, ClipPoint, NodeBindingSlot, RelativeTarget},
};

pub(super) fn copy_pattern(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    source: &Pattern,
) -> Result<Pattern, CopyModelError> {
    let Pattern {
        id,
        name,
        description,
        length,
        notes,
        note_order,
        node_slots,
        automation,
        note_graph,
    } = source;
    Ok(Pattern {
        id: owned(plan, *id)?,
        name: name.clone(),
        description: description.clone(),
        length: *length,
        notes: notes
            .iter()
            .map(|n| copy_note(plan, bindings, n))
            .collect::<Result<_, _>>()?,
        note_order: note_order
            .iter()
            .map(|n| owned(plan, *n))
            .collect::<Result<_, _>>()?,
        node_slots: slots(plan, node_slots)?,
        automation: lanes(plan, automation)?,
        note_graph: note_graph
            .map(|id| bindings.references().required(id))
            .transpose()?,
    })
}
pub(super) fn copy_clip(
    plan: &CopyContext,
    source: &AutomationClip,
) -> Result<AutomationClip, CopyModelError> {
    let AutomationClip {
        id,
        name,
        description,
        length,
        node_slots,
        lanes: source_lanes,
    } = source;
    Ok(AutomationClip {
        id: owned(plan, *id)?,
        name: name.clone(),
        description: description.clone(),
        length: *length,
        node_slots: slots(plan, node_slots)?,
        lanes: lanes(plan, source_lanes)?,
    })
}
fn slots(
    plan: &CopyContext,
    slots: &[NodeBindingSlot],
) -> Result<Vec<NodeBindingSlot>, CopyModelError> {
    slots
        .iter()
        .map(|slot| {
            let NodeBindingSlot { id, name } = slot;
            Ok(NodeBindingSlot {
                id: owned(plan, *id)?,
                name: name.clone(),
            })
        })
        .collect()
}
fn lanes(plan: &CopyContext, lanes: &[ClipLane]) -> Result<Vec<ClipLane>, CopyModelError> {
    lanes
        .iter()
        .map(|lane| {
            let ClipLane { id, target, points } = lane;
            Ok(ClipLane {
                id: owned(plan, *id)?,
                target: relative(plan, target)?,
                points: points
                    .iter()
                    .map(|point| {
                        let ClipPoint { at, value, curve } = point;
                        ClipPoint {
                            at: *at,
                            value: *value,
                            curve: *curve,
                        }
                    })
                    .collect(),
            })
        })
        .collect()
}
fn relative(plan: &CopyContext, target: &RelativeTarget) -> Result<RelativeTarget, CopyModelError> {
    Ok(match target {
        RelativeTarget::ThisTrackPerformanceMix(p) => RelativeTarget::ThisTrackPerformanceMix(*p),
        RelativeTarget::ThisTrackPitch => RelativeTarget::ThisTrackPitch,
        RelativeTarget::ThisSourceChannelMix(p) => RelativeTarget::ThisSourceChannelMix(*p),
        RelativeTarget::ThisSourceInstanceTrim => RelativeTarget::ThisSourceInstanceTrim,
        RelativeTarget::ThisSourcePatchTrim => RelativeTarget::ThisSourcePatchTrim,
        RelativeTarget::Node { slot, parameter } => RelativeTarget::Node {
            slot: owned(plan, *slot)?,
            parameter: parameter.clone(),
        },
        RelativeTarget::ThisTarget(p) => RelativeTarget::ThisTarget(p.clone()),
    })
}
fn copy_note(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    source: &Note,
) -> Result<Note, CopyModelError> {
    let Note {
        id,
        start,
        duration,
        pitch,
        velocity,
        legato,
        glide,
        expression,
        ornament,
        note_graph,
    } = source;
    if let Some(glide) = glide {
        let NoteGlide {
            from: _,
            time: _,
            interpolation: _,
        } = glide;
    }
    if let Some(expression) = expression {
        let NoteExpression {
            vibrato,
            accent: _,
            gate: _,
            ghost: _,
            probability: _,
        } = expression;
        if let Some(vibrato) = vibrato {
            let Vibrato {
                depth: _,
                rate: _,
                delay: _,
                shape: _,
            } = vibrato;
        }
    }
    if let Some(ornament) = ornament {
        let Ornament {
            count: _,
            spacing: _,
            spacing_curve: _,
            dynamics: _,
            placement: _,
            pitch_offset: _,
            grace_gate: _,
        } = ornament;
    }
    Ok(Note {
        id: owned(plan, *id)?,
        start: *start,
        duration: *duration,
        pitch: *pitch,
        velocity: *velocity,
        legato: *legato,
        glide: glide.clone(),
        expression: expression.clone(),
        ornament: ornament.clone(),
        note_graph: note_graph
            .map(|id| bindings.references().required(id))
            .transpose()?,
    })
}
