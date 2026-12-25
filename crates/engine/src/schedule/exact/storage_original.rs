//! Frozen exact admission from 932c049e; imports/caller/type/visibility only.
use super::*;
use std::collections::{HashMap, hash_map::Entry};
pub(super) fn admit(
    plan: &CompiledPlan,
    issuer: &ExactNoteIssuer,
    events: &[ExactPlanEvent],
) -> Result<AdmittedExactCompiledStream, ExactCompiledStreamError> {
    let expected = plan.id();
    let issued_by = issuer.id();
    let mut previous: Option<PlanPosition> = None;
    let mut positions = Vec::with_capacity(events.len());
    let mut lifetimes: HashMap<ExactNoteReference, Lifetime> = HashMap::new();

    for (event_index, event) in events.iter().copied().enumerate() {
        if let Some(previous) = previous
            && event.position() < previous
        {
            return Err(ExactCompiledStreamError::EventsOutOfOrder {
                event_index,
                previous,
                position: event.position(),
            });
        }
        previous = Some(event.position());

        let actual = event.payload().plan();
        if actual != expected {
            return Err(ExactCompiledStreamError::ForeignPlan {
                event_index,
                expected,
                actual,
            });
        }

        let forbidden = match event.payload().addressed() {
            StampPayload::SetParameter { slot, value } => plan
                .parameter_targets()
                .get(slot.index())
                .is_some_and(|target| {
                    target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                        && value != crate::quantities::ParameterValue::ZERO
                })
                .then_some(slot),
            StampPayload::Controller(change) => {
                let slot = change.slot().parameter();
                plan.parameter_targets()
                    .get(slot.index())
                    .is_some_and(|target| {
                        target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                    })
                    .then_some(slot)
            }
            _ => None,
        };
        if let Some(slot) = forbidden {
            return Err(ExactCompiledStreamError::NoteContextWrite { event_index, slot });
        }
        if let Some((note, slot, key)) = event.payload().note() {
            if note.issuer() != issued_by {
                return Err(ExactCompiledStreamError::ForeignReference {
                    event_index,
                    expected: issued_by,
                    actual: note.issuer(),
                });
            }
            if matches!(event.payload(), ExactCompiledPayload::NoteOn { .. }) {
                match lifetimes.entry(note) {
                    Entry::Occupied(first) => {
                        return Err(ExactCompiledStreamError::DuplicateNoteOn {
                            event_index,
                            note_on_index: first.get().note_on_index,
                        });
                    }
                    Entry::Vacant(vacant) => {
                        vacant.insert(Lifetime {
                            note_on_index: event_index,
                            slot,
                            key,
                            released: None,
                        });
                    }
                }
            } else {
                let Some(lifetime) = lifetimes.get_mut(&note) else {
                    return Err(ExactCompiledStreamError::UnknownReference { event_index });
                };
                if lifetime.slot != slot || lifetime.key != key {
                    return Err(ExactCompiledStreamError::AddressMismatch {
                        event_index,
                        note_on_index: lifetime.note_on_index,
                    });
                }
                if matches!(event.payload(), ExactCompiledPayload::NoteOff { .. }) {
                    if let Some(first_release_index) = lifetime.released {
                        return Err(ExactCompiledStreamError::DuplicateRelease {
                            event_index,
                            first_release_index,
                        });
                    }
                    lifetime.released = Some(event_index);
                } else if lifetime.released.is_some() {
                    // A displaced release keeps the voice reserved, not the source
                    // note open. Displacing a later update by the same fade would
                    // place it after the rendered release and silently orphan it.
                    return Err(ExactCompiledStreamError::Lifecycle(
                        SchedulePrepareError::UnmatchedExpression { event_index },
                    ));
                }
            }
        }
        positions.push(event.position());
    }

    admit_linear(&positions, plan.compiled_event_share())?;

    // The lifecycle, by the commit body itself rather than a description of it. A fresh
    // partition is what a first schedule stamps against; its stamped output is
    // discarded, so the epoch it carries names nothing.
    let mut partition =
        crate::identity::IdentityTable::from_admitted_ranges(plan.note_producer_ranges())
            .map_err(ExactCompiledStreamError::Partition)?;
    let origin = events.first().map_or(PlanPosition::ZERO, |e| e.position());
    let walk: Vec<AtPlanTime> = events
        .iter()
        .copied()
        .map(|event| AtPlanTime { event, origin })
        .collect();
    crate::schedule::commit(&mut partition, plan, StreamEpoch::from_raw(0), &walk)
        .map_err(ExactCompiledStreamError::Lifecycle)?;

    Ok(AdmittedExactCompiledStream {
        plan: expected,
        issuer: issued_by,
        events: events.to_vec(),
    })
}
