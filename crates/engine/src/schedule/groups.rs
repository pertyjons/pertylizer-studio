//! Cold group-capacity checks shared by admission and both stamping families.
use super::*;
use crate::identity::{IdentityError, ProducerId};

/// Additional grouped lifetime failure, before any engine identity is minted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GroupedLifetimeFault {
    #[error("the plan declares no compiled note producer")]
    NoProducer,
    #[error("release has no matching live note")]
    Release,
    #[error("per-note update has no matching live note")]
    Expression,
}

/// Positions and optional group-book scratch plus the retained keyed event array.
/// Borrowed plan/input and later placement/stamping owners are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct CompiledAdmissionStorageQuote {
    construction: crate::quantities::PreparedBytes,
    retained: crate::quantities::PreparedBytes,
}
impl CompiledAdmissionStorageQuote {
    pub fn for_plan(
        plan: &CompiledPlan,
        events: ScheduleEventCount,
    ) -> Result<Self, ScheduleStorageError> {
        let expanded = if articulation::required(plan) {
            events
                .get()
                .checked_mul(2)
                .ok_or(ScheduleStorageError::Layout)?
        } else {
            events.get()
        };
        let retained = storage::bytes::<PlanEvent>(expanded)?;
        let positions = storage::bytes::<PlanPosition>(events.get())?;
        let book = if plan.has_voice_group_policy() {
            ScheduleStorageQuote::for_plan(plan, ScheduleEventCount::new(expanded))?
                .validation_backing_bound()
        } else {
            crate::quantities::PreparedBytes::NONE
        };
        // The group book is dropped before copying retained events. Positions
        // remain alive until the admitted value is returned.
        let construction = if expanded > events.get() {
            let press = storage::add(
                storage::bytes::<articulation::Press>(events.get())?,
                storage::bytes::<Option<usize>>(events.get())?,
            )?;
            let scan = storage::add(storage::bytes::<PlanPosition>(expanded)?, book)?;
            storage::add(
                storage::add(positions, retained)?,
                storage::add(storage::bytes::<usize>(expanded)?, press.max(scan))?,
            )?
        } else {
            storage::add(positions, book.max(retained))?
        };
        Ok(Self {
            construction,
            retained,
        })
    }
    pub const fn construction_backing_bound(self) -> crate::quantities::PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> crate::quantities::PreparedBytes {
        self.retained
    }
}

/// No allocation, purge, source mutation or identity issuance on refusal.
pub(crate) fn check<T: Copy>(
    book: &OpenNotes<T>,
    plan: &CompiledPlan,
    producer: ProducerId,
    now: u64,
    note: crate::plan::NoteSlot,
) -> Result<(), IdentityError> {
    if !plan.has_voice_group_policy() {
        return Ok(());
    }
    let instrument = plan
        .note_voice_group(note)
        .ok_or(IdentityError::GroupTarget { note })?;
    let grant = plan
        .voice_group_grants()
        .iter()
        .find(|grant| grant.producer() == producer && grant.instrument() == instrument)
        .ok_or(IdentityError::GroupNotGranted {
            producer,
            instrument,
        })?;
    let mut held = 0u32;
    for entry in &book.entries {
        if entry.ends.is_some_and(|ends| ends <= now) {
            continue;
        }
        let group = plan
            .note_voice_group(entry.slot)
            .ok_or(IdentityError::GroupTarget { note: entry.slot })?;
        if group == instrument {
            held = held
                .checked_add(1)
                .ok_or(IdentityError::GroupPolicyLayout)?;
            if held >= grant.notes().get() && !grant.stealing().steals() {
                return Err(IdentityError::GroupCapacity {
                    producer,
                    instrument,
                    admitted: grant.notes(),
                });
            }
        }
    }
    Ok(())
}

/// Run group validation only after the complete structural/pairing walk, so an
/// early capacity fault cannot hide a later malformed address or unmatched edge.
/// Reuse the completed scratch book: this adds no allocation or identity mutation.
pub(crate) fn preflight(
    book: &mut OpenNotes<()>,
    plan: &CompiledPlan,
    events: impl IntoIterator<Item = (u64, StampPayload)>,
) -> Result<(), SchedulePrepareError> {
    if !plan.has_voice_group_policy() {
        return Ok(());
    }
    book.entries.clear();
    book.stolen.clear();
    for (event_index, (now, payload)) in events.into_iter().enumerate() {
        match payload {
            StampPayload::NoteOn { note, .. } => {
                let producer = plan
                    .compiled_note_producer()
                    .ok_or(SchedulePrepareError::NoCompiledNoteProducer { event_index })?;
                check(book, plan, producer, now, note.slot).map_err(|source| {
                    SchedulePrepareError::Identity {
                        event_index,
                        source,
                    }
                })?;
                match book.open_for_plan_with::<storage::Fixed>(now, note, (), Some(plan))? {
                    Opened::Admitted | Opened::Stole(_) => {}
                    Opened::Refused => {
                        return Err(SchedulePrepareError::Identity {
                            event_index,
                            source: IdentityError::GroupPolicyLayout,
                        });
                    }
                }
            }
            StampPayload::NoteOff { note } if book.close_at(now, note) == Closed::Unmatched => {
                return Err(SchedulePrepareError::UnmatchedRelease { event_index });
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn admit(plan: &CompiledPlan, events: &[PlanEvent]) -> Result<(), CompiledStreamError> {
    if !plan.has_voice_group_policy() {
        return Ok(());
    }
    let mut book = storage::validation_book(plan, ScheduleEventCount::new(events.len()))?;
    let producer = plan.compiled_note_producer();
    for (event_index, event) in events.iter().copied().enumerate() {
        let now = event.position().as_u64();
        match event.payload() {
            CompiledPayload::NoteOn { slot, key, .. } => {
                let producer = producer.ok_or(CompiledStreamError::GroupedLifetime {
                    event_index,
                    fault: GroupedLifetimeFault::NoProducer,
                })?;
                check(&book, plan, producer, now, slot).map_err(|source| {
                    CompiledStreamError::GroupIdentity {
                        event_index,
                        source,
                    }
                })?;
                match book.open_for_plan_with::<storage::Fixed>(
                    now,
                    NoteAddress::keyed(slot, key),
                    (),
                    Some(plan),
                )? {
                    Opened::Admitted | Opened::Stole(_) => {}
                    Opened::Refused => {
                        return Err(CompiledStreamError::GroupIdentity {
                            event_index,
                            source: IdentityError::GroupPolicyLayout,
                        });
                    }
                }
            }
            CompiledPayload::NoteOff { slot, key } => {
                if book.close(now, slot, key) == Closed::Unmatched {
                    return Err(CompiledStreamError::GroupedLifetime {
                        event_index,
                        fault: GroupedLifetimeFault::Release,
                    });
                }
            }
            CompiledPayload::Bend { slot, key, .. }
            | CompiledPayload::Expression { slot, key, .. } => {
                if book.find(now, slot, key).is_none() && !book.taken(slot, key) {
                    return Err(CompiledStreamError::GroupedLifetime {
                        event_index,
                        fault: GroupedLifetimeFault::Expression,
                    });
                }
            }
            CompiledPayload::SetParameter { .. } | CompiledPayload::Controller(_) => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
