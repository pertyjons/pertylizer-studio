//! Read-only selectors used before any live identity mutation. No allocation,
//! refcount operation, source mutation or cross-producer mutable quota state.
use super::{GroupPolicy, IdentityError, ProducerId, Range};
use crate::{plan::NoteSlot, quantities::HeldNoteCount};
impl GroupPolicy {
    pub(in crate::identity) const fn plan_id(&self) -> crate::plan::PlanId {
        self.plan
    }

    pub(in crate::identity) fn note_range(
        &self,
        producer: ProducerId,
        note: NoteSlot,
    ) -> Result<Range, IdentityError> {
        let group = self
            .targets
            .get(note.index())
            .copied()
            .flatten()
            .filter(|_| note.plan() == self.plan)
            .ok_or(IdentityError::GroupTarget { note })?;
        let column = usize::from(producer.as_u16());
        if column >= self.producers.get() {
            return Err(IdentityError::GroupNotGranted {
                producer,
                instrument: group,
            });
        }
        let index = note
            .index()
            .checked_mul(self.producers.get())
            .and_then(|start| start.checked_add(column))
            .ok_or(IdentityError::GroupPolicyLayout)?;
        self.lookup
            .get(index)
            .copied()
            .flatten()
            .ok_or(IdentityError::GroupNotGranted {
                producer,
                instrument: group,
            })
    }
    pub(in crate::identity) fn note_capacity_error(
        &self,
        producer: ProducerId,
        note: NoteSlot,
        retired: u32,
    ) -> IdentityError {
        let Some(instrument) = self.targets.get(note.index()).copied().flatten() else {
            return IdentityError::GroupTarget { note };
        };
        match self.note_range(producer, note) {
            Ok(_) if retired > 0 => IdentityError::GroupRangeEroded {
                producer,
                instrument,
            },
            Ok(range) => IdentityError::GroupCapacity {
                producer,
                instrument,
                admitted: HeldNoteCount::measured(range.len),
            },
            Err(error) => error,
        }
    }
}
