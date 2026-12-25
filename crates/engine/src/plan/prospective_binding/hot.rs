//! Allocation-free structural lookups; every answer proves its inverse first.
use super::{NoteBindings, ParameterBindings, PlanBindings};
use crate::plan::{
    ContinuationError, NoteSlot, ParameterSlot, PlanId, binding::ProspectiveBindings,
};

impl ParameterBindings {
    pub(crate) const fn old_plan(&self) -> PlanId {
        self.old
    }
    pub(crate) const fn new_plan(&self) -> PlanId {
        self.new
    }
    pub(crate) fn mapped(&self, old: ParameterSlot) -> Option<ParameterSlot> {
        if old.plan() != self.old {
            return None;
        }
        let destination = *self.destinations.get(old.index())?.as_ref()?;
        let source = *self.sources.get(destination.index())?.as_ref()?;
        (source == old && destination.plan() == self.new).then_some(destination)
    }
}

impl<'a> PlanBindings<'a> {
    pub(crate) fn new(
        notes: &'a NoteBindings,
        parameters: &'a ParameterBindings,
    ) -> Result<Self, ContinuationError> {
        if notes.old_plan() != parameters.old_plan() || notes.new_plan() != parameters.new_plan() {
            return Err(ContinuationError::Binding);
        }
        Ok(Self { notes, parameters })
    }
}

impl ProspectiveBindings for PlanBindings<'_> {
    fn old_plan(self) -> PlanId {
        self.parameters.old_plan()
    }
    fn new_plan(self) -> PlanId {
        self.parameters.new_plan()
    }
    fn accepts_note(self, slot: NoteSlot) -> bool {
        self.notes.accepts_note(slot)
    }
    fn accepts_parameter(self, slot: ParameterSlot) -> bool {
        self.parameters.mapped(slot).is_some()
    }
    /// An unaccepted slot is left unchanged; the acceptance pass already refused it.
    fn note(self, slot: NoteSlot) -> NoteSlot {
        let mut slot = slot;
        self.notes.apply_note(&mut slot);
        slot
    }
    fn parameter(self, slot: ParameterSlot) -> ParameterSlot {
        self.parameters.mapped(slot).unwrap_or(slot)
    }
}
