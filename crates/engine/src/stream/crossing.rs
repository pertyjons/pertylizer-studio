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
use crate::schedule::{ScheduleStorageError, storage as arrays};
use hot::{gate_at, reaches};

pub(super) fn expanded_capacity(
    plan: &CompiledPlan,
    events: usize,
) -> Result<usize, ScheduleStorageError> {
    let groups =
        plan.note_targets()
            .iter()
            .enumerate()
            .try_fold(1usize, |maximum, (index, _)| {
                let note = crate::plan::NoteSlot::new(plan.id(), index);
                let groups = plan
                    .note_magnitudes_of(note)
                    .len()
                    .checked_add(1)
                    .ok_or(ScheduleStorageError::Layout)?;
                Ok::<_, ScheduleStorageError>(maximum.max(groups))
            })?;
    let rows = plan
        .parameter_targets()
        .iter()
        .try_fold(1usize, |maximum, target| {
            Ok::<_, ScheduleStorageError>(
                maximum.max(
                    usize::try_from(target.instances.get())
                        .map_err(|_| ScheduleStorageError::Layout)?,
                ),
            )
        })?;
    // One restore per unprotected nonempty row span, at most one span per
    // instance. Every other event needs only one output record.
    events
        .checked_mul(groups)
        .and_then(|n| n.checked_mul(rows))
        .ok_or(ScheduleStorageError::Layout)
}
pub(super) fn expansion_backing(
    plan: &CompiledPlan,
    events: usize,
) -> Result<crate::quantities::PreparedBytes, ScheduleStorageError> {
    let output = expanded_capacity(plan, events)?;
    let voices =
        usize::try_from(plan.voice_instances().get()).map_err(|_| ScheduleStorageError::Layout)?;
    let rows = plan
        .parameter_targets()
        .iter()
        .try_fold(0usize, |maximum, target| {
            Ok::<_, ScheduleStorageError>(
                maximum.max(
                    usize::try_from(target.instances.get())
                        .map_err(|_| ScheduleStorageError::Layout)?,
                ),
            )
        })?;
    let mut bytes = arrays::bytes::<TimedEvent>(events)?;
    for term in [
        arrays::bytes::<TimedEvent>(output)?,
        arrays::bytes::<PlanPosition>(output)?,
        arrays::bytes::<
            Option<(
                crate::identity::NoteIdentity,
                crate::plan::NoteSlot,
                Option<SampleTime>,
            )>,
        >(voices)?,
        arrays::bytes::<bool>(rows)?,
    ] {
        bytes = arrays::add(bytes, term)?;
    }
    Ok(bytes)
}

pub(super) fn expand(
    plan: &CompiledPlan,
    events: Vec<TimedEvent>,
) -> Result<Vec<TimedEvent>, super::ActivationBuildError> {
    let count = usize::try_from(plan.voice_instances().get())
        .map_err(|_| super::ActivationBuildError::CrossingGateLayout)?;
    let mut held = super::storage::filled(count, None, "crossing held notes")?;
    let capacity = events.iter().try_fold(0usize, |total, event| {
        let count = if let EventPayload::ScopedRestore(restore) = event.payload()
            && let Some(note) = restore.crossing_note()
        {
            let mut rows = 0usize;
            for position in 0..=plan.note_magnitudes_of(note).len() {
                let Some(group) = gate_at(plan, note, position) else {
                    continue;
                };
                let target = plan
                    .parameter_targets()
                    .get(group.index())
                    .ok_or(super::ActivationBuildError::CrossingGateLayout)?;
                rows = rows
                    .checked_add(
                        usize::try_from(target.instances.get())
                            .map_err(|_| super::ActivationBuildError::CrossingGateLayout)?,
                    )
                    .ok_or(super::ActivationBuildError::CrossingGateLayout)?;
            }
            rows
        } else {
            1
        };
        total
            .checked_add(count)
            .ok_or(super::ActivationBuildError::CrossingGateLayout)
    })?;
    let mut output = arrays::reserve(capacity, "crossing events")?;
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
                        arrays::push(
                            &mut output,
                            TimedEvent::new(
                                event.envelope(),
                                EventPayload::SetParameter {
                                    slot: group,
                                    value: ParameterValue::ZERO,
                                },
                            ),
                            "crossing events",
                        )?;
                        continue;
                    }
                    let count = target.instances.get();
                    let mut protected_rows = super::storage::filled(
                        usize::try_from(count)
                            .map_err(|_| super::ActivationBuildError::CrossingGateLayout)?,
                        false,
                        "crossing protected rows",
                    )?;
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
                        arrays::push(
                            &mut output,
                            TimedEvent::new(
                                event.envelope(),
                                EventPayload::ScopedRestore(
                                    ScopedParameterRestore::exclusive_gate(group, span),
                                ),
                            ),
                            "crossing events",
                        )?;
                    }
                }
                continue;
            }
            _ => {}
        }
        arrays::push(&mut output, event, "crossing events")?;
    }
    let mut positions = arrays::reserve(output.len(), "crossing positions")?;
    for event in &output {
        arrays::push(
            &mut positions,
            PlanPosition::new(event.envelope().time().as_u64()),
            "crossing positions",
        )?;
    }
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
