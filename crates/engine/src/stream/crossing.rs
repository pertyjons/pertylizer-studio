//! Crossing-note gates are restored only on instances not held by future notes.
use crate::{
    plan::{CompiledPlan, ParameterInstanceSpan},
    quantities::ParameterValue,
    render::{EventPayload, NoteEdge, ScopedParameterRestore, TimedEvent},
    schedule::{CompiledEvent, StampPayload, StampSource},
    time::{PlanPosition, SampleTime},
};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CrossingMode {
    Expand,
    Logical,
}
#[derive(Clone, Copy)]
pub(super) struct ActivationEvent {
    time: SampleTime,
    payload: StampPayload,
}
impl ActivationEvent {
    pub(super) const fn addressed(time: SampleTime, payload: StampPayload) -> Self {
        Self { time, payload }
    }
    pub(super) const fn crossing(time: SampleTime, restore: ScopedParameterRestore) -> Self {
        Self {
            time,
            payload: StampPayload::CrossingGate(restore),
        }
    }
}
impl StampSource for ActivationEvent {
    fn stamp_time(self) -> SampleTime {
        self.time
    }
    fn stamp_payload(self) -> StampPayload {
        self.payload
    }
}
pub(crate) mod hot;
use hot::{gate_at, reaches};

pub(super) fn expand(
    plan: &CompiledPlan,
    events: Vec<TimedEvent>,
) -> Result<Vec<TimedEvent>, super::ActivationBuildError> {
    let count = usize::try_from(plan.voice_instances().get())
        .map_err(|_| super::ActivationBuildError::CrossingGateLayout)?;
    let mut held = vec![None; count];
    let mut output = Vec::new();
    for event in events {
        match event.payload() {
            EventPayload::Note {
                identity,
                edge: NoteEdge::On { slot, .. },
            } => {
                *held
                    .get_mut(usize::from(identity.index()))
                    .ok_or(super::ActivationBuildError::CrossingGateLayout)? =
                    Some((identity, slot, None));
            }
            EventPayload::Note {
                identity,
                edge: NoteEdge::Off,
            } => {
                if let Some(entry) = held.get_mut(usize::from(identity.index()))
                    && entry.is_some_and(|(current, _, _)| current == identity)
                {
                    *entry = None;
                }
            }
            EventPayload::Fade { identity, frames } => {
                if let Some(Some((current, _, until))) = held.get_mut(usize::from(identity.index()))
                    && *current == identity
                {
                    *until = Some(
                        event
                            .envelope()
                            .time()
                            .checked_add(frames)
                            .map_err(|_| super::ActivationBuildError::CrossingGateLayout)?,
                    );
                }
            }
            EventPayload::ScopedRestore(restore) if restore.crossing_note().is_some() => {
                let Some(note) = restore.crossing_note() else {
                    continue;
                };
                for position in 0..=plan.note_magnitudes_of(note).len() {
                    let Some(group) = gate_at(plan, note, position) else {
                        continue;
                    };
                    let target = plan
                        .parameter_targets()
                        .get(group.index())
                        .ok_or(super::ActivationBuildError::CrossingGateLayout)?;
                    if target.instances.get() == 1 && target.voice_group.is_none() {
                        output.push(TimedEvent::new(
                            event.envelope(),
                            EventPayload::SetParameter {
                                slot: group,
                                value: ParameterValue::ZERO,
                            },
                        ));
                        continue;
                    }
                    let count = target.instances.get();
                    let mut protected_rows = vec![
                        false;
                        usize::try_from(count).map_err(|_| {
                            super::ActivationBuildError::CrossingGateLayout
                        })?
                    ];
                    for (identity, slot, until) in held.iter().flatten() {
                        if until.is_none_or(|end| end > event.envelope().time())
                            && reaches(plan, *slot, group)
                        {
                            let row = plan
                                .parameter_row_for_identity(group, identity.index())
                                .ok_or(super::ActivationBuildError::CrossingGateLayout)?;
                            let offset = row
                                .index()
                                .checked_sub(group.index())
                                .ok_or(super::ActivationBuildError::CrossingGateLayout)?;
                            *protected_rows
                                .get_mut(offset)
                                .ok_or(super::ActivationBuildError::CrossingGateLayout)? = true;
                        }
                    }
                    let mut index = 0_usize;
                    while index < protected_rows.len() {
                        if protected_rows[index] {
                            index += 1;
                            continue;
                        }
                        let first = index;
                        while index < protected_rows.len() && !protected_rows[index] {
                            index += 1;
                        }
                        let first = u32::try_from(first)
                            .map_err(|_| super::ActivationBuildError::CrossingGateLayout)?;
                        let end = u32::try_from(index)
                            .map_err(|_| super::ActivationBuildError::CrossingGateLayout)?;
                        let span =
                            ParameterInstanceSpan::checked(first, end - first, target.instances)
                                .ok_or(super::ActivationBuildError::CrossingGateLayout)?;
                        output.push(TimedEvent::new(
                            event.envelope(),
                            EventPayload::ScopedRestore(ScopedParameterRestore::exclusive_gate(
                                group, span,
                            )),
                        ));
                    }
                }
                continue;
            }
            _ => {}
        }
        output.push(event);
    }
    let positions: Vec<_> = output
        .iter()
        .map(|event| PlanPosition::new(event.envelope().time().as_u64()))
        .collect();
    crate::admit::admit_linear(&positions, plan.compiled_event_share())
        .map_err(|source| super::ActivationBuildError::CrossingGateShare { source })?;
    Ok(output)
}

/// Both admitted input families retain their complete note address in this walk.
pub(crate) trait ActivationInput: Copy {
    fn position(self) -> PlanPosition;
    fn addressed(self) -> StampPayload;
}
impl ActivationInput for crate::schedule::PlanEvent {
    fn position(self) -> PlanPosition {
        self.position()
    }
    fn addressed(self) -> StampPayload {
        CompiledEvent::new(SampleTime::ZERO, self.payload()).stamp_payload()
    }
}
impl ActivationInput for crate::schedule::exact::ExactPlanEvent {
    fn position(self) -> PlanPosition {
        self.position()
    }
    fn addressed(self) -> StampPayload {
        self.payload().addressed()
    }
}
