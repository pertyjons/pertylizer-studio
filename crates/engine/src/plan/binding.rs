//! Plan relabelling for prospective owners, separately validated before any mutation.
//!
//! Two laws implement [`ProspectiveBindings`]: [`FixedPlanBindings`] retags an unchanged
//! index layout, and the structural law in `prospective_binding` maps stable authored
//! addresses. Every hot owner is generic over the trait, so neither law has a second
//! traversal or a silent fallback.
use super::{CompiledPlan, ContinuationError, NoteSlot, ParameterSlot, PlanId};
use crate::{
    quantities::SlotCount,
    render::{EventPayload, NoteEdge, TimedEvent},
};

/// One immutable old-plan to new-plan relabelling of prospective note and parameter slots.
///
/// `note` and `parameter` are total only after the matching `accepts_*` returned true for
/// the same slot; callers run a complete acceptance pass over every owner first.
pub(crate) trait ProspectiveBindings: Copy {
    fn old_plan(self) -> PlanId;
    fn new_plan(self) -> PlanId;
    fn accepts_note(self, slot: NoteSlot) -> bool;
    /// The structural law accepts only an addressable group's first row; the fixed law's
    /// identical row table also admits interior rows, which keep their unchanged index.
    fn accepts_parameter(self, slot: ParameterSlot) -> bool;
    /// The caller preflighted this actual slot; no new authority is constructed.
    fn note(self, slot: NoteSlot) -> NoteSlot;
    /// The caller preflighted this actual group.
    fn parameter(self, slot: ParameterSlot) -> ParameterSlot;

    fn accepts_event(self, event: TimedEvent) -> bool {
        match event.payload() {
            EventPayload::SetParameter { slot, .. } => self.accepts_parameter(slot),
            EventPayload::Controller(change) => self.accepts_parameter(change.slot().parameter()),
            EventPayload::RestoreController(restore) => {
                self.accepts_parameter(restore.slot.parameter())
            }
            EventPayload::ScopedRestore(restore) => {
                restore.crossing_note().is_none() && self.accepts_parameter(restore.slot())
            }
            EventPayload::Note {
                edge: NoteEdge::On { slot, .. },
                ..
            } => self.accepts_note(slot),
            EventPayload::Note {
                edge: NoteEdge::Off,
                ..
            }
            | EventPayload::ReleaseGroup(_)
            | EventPayload::Fade { .. }
            | EventPayload::Reset { .. }
            | EventPayload::Expression { .. }
            | EventPayload::Bend { .. } => true,
        }
    }

    /// Apply only after every prospective owner has passed preflight.
    fn event(self, event: TimedEvent) -> TimedEvent {
        let payload = match event.payload() {
            EventPayload::SetParameter { slot, value } => EventPayload::SetParameter {
                slot: self.parameter(slot),
                value,
            },
            EventPayload::Controller(mut change) => {
                change.apply_plan_bindings(self);
                EventPayload::Controller(change)
            }
            EventPayload::RestoreController(mut restore) => {
                restore.apply_plan_bindings(self);
                EventPayload::RestoreController(restore)
            }
            EventPayload::ScopedRestore(mut restore) => {
                restore.apply_plan_bindings(self);
                EventPayload::ScopedRestore(restore)
            }
            EventPayload::Note {
                identity,
                edge:
                    NoteEdge::On {
                        slot,
                        key,
                        velocity,
                        articulation,
                    },
            } => EventPayload::Note {
                identity,
                edge: NoteEdge::On {
                    slot: self.note(slot),
                    key,
                    velocity,
                    articulation,
                },
            },
            unchanged @ (EventPayload::Note {
                edge: NoteEdge::Off,
                ..
            }
            | EventPayload::ReleaseGroup(_)
            | EventPayload::Fade { .. }
            | EventPayload::Reset { .. }
            | EventPayload::Expression { .. }
            | EventPayload::Bend { .. }) => unchanged,
        };
        TimedEvent::new(event.envelope(), payload)
    }
}

#[derive(Clone, Copy, Debug)]
#[must_use]
pub(crate) struct FixedPlanBindings {
    from: PlanId,
    to: PlanId,
    notes: SlotCount,
    parameters: SlotCount,
}

impl FixedPlanBindings {
    pub(crate) fn prepare(
        from: &CompiledPlan,
        to: &CompiledPlan,
    ) -> Result<Self, ContinuationError> {
        if from.id() == to.id()
            || from.note_targets().len() != to.note_targets().len()
            || from.parameter_targets().len() != to.parameter_targets().len()
        {
            return Err(ContinuationError::Binding);
        }
        Ok(Self {
            from: from.id(),
            to: to.id(),
            notes: SlotCount::measured(
                u32::try_from(from.note_targets().len()).map_err(|_| ContinuationError::Binding)?,
            ),
            parameters: SlotCount::measured(
                u32::try_from(from.parameter_targets().len())
                    .map_err(|_| ContinuationError::Binding)?,
            ),
        })
    }
}

impl ProspectiveBindings for FixedPlanBindings {
    fn old_plan(self) -> PlanId {
        self.from
    }
    fn new_plan(self) -> PlanId {
        self.to
    }
    fn accepts_note(self, slot: NoteSlot) -> bool {
        let Ok(index) = u32::try_from(slot.index()) else {
            return false;
        };
        slot.plan() == self.from && index < self.notes.get()
    }
    fn accepts_parameter(self, slot: ParameterSlot) -> bool {
        let Ok(index) = u32::try_from(slot.index()) else {
            return false;
        };
        slot.plan() == self.from && index < self.parameters.get()
    }
    fn note(self, slot: NoteSlot) -> NoteSlot {
        NoteSlot::new(self.to, slot.index())
    }
    /// The fixed proof made every row identical, so an index retag is the whole map.
    fn parameter(self, slot: ParameterSlot) -> ParameterSlot {
        ParameterSlot::new(self.to, slot.index())
    }
}
