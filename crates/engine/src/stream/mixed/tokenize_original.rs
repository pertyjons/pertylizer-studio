//! Frozen pre-bounded tokenizer, test-only semantic oracle.
use super::*;
pub(super) fn tokenize_compiled_original<E: StampSource>(
    plan: &CompiledPlan,
    producer: ProducerId,
    span: Range,
    epoch: StreamEpoch,
    events: &[E],
) -> Result<MixedTokenized, MixedTokenizeError> {
    use MixedTokenizeError::{Schedule, UnexpectedWriter};

    let expected = plan.id();
    let capacity = span.len;
    let compiled_producer = plan.compiled_note_producer();
    if let Some(planned) = compiled_producer {
        let planned_len = plan
            .note_producer_ranges()
            .get(usize::from(planned.as_u16()))
            .map_or(0, |range| range.get());
        if planned != producer || planned_len != capacity {
            return Err(Schedule(SchedulePrepareError::CompiledRangeMismatch {
                producer: planned,
                owned: producer,
                planned: HeldNoteCount::measured(planned_len),
                actual: HeldNoteCount::measured(capacity),
            }));
        }
    }
    let foreign = |event_index, actual: PlanId| {
        Schedule(SchedulePrepareError::ForeignPlan {
            event_index,
            expected,
            actual,
        })
    };

    let mut sounding: OpenNotes<()> = OpenNotes::new(capacity, crate::ir::StealingPolicy::None);
    for (event_index, event) in events.iter().copied().enumerate() {
        let now = event.stamp_time().as_u64();
        match event.stamp_payload() {
            StampPayload::CrossingGate(_)
            | StampPayload::Controller(_)
            | StampPayload::SetParameter { .. } => {
                return Err(UnexpectedWriter { event_index });
            }
            StampPayload::NoteOn { note, .. } => {
                let slot = note.slot;
                if slot.plan() != expected {
                    return Err(foreign(event_index, slot.plan()));
                }
                if compiled_producer.is_none() {
                    return Err(Schedule(SchedulePrepareError::NoCompiledNoteProducer {
                        event_index,
                    }));
                }
                // Legacy global over-emission is pass two's to report.
                if sounding.open_at(now, note, ()) == Opened::Refused {
                    sounding.record_at(now, note, ());
                }
            }
            StampPayload::NoteOff { note } => {
                let slot = note.slot;
                if slot.plan() != expected {
                    return Err(foreign(event_index, slot.plan()));
                }
                if sounding.close_at(now, note) == Closed::Unmatched {
                    return Err(Schedule(SchedulePrepareError::UnmatchedRelease {
                        event_index,
                    }));
                }
            }
            StampPayload::Expression { note, .. } | StampPayload::Bend { note, .. } => {
                let slot = note.slot;
                if slot.plan() != expected {
                    return Err(foreign(event_index, slot.plan()));
                }
                if sounding.find_at(now, note).is_none() {
                    return Err(Schedule(SchedulePrepareError::UnmatchedExpression {
                        event_index,
                    }));
                }
            }
        }
    }

    crate::schedule::groups::preflight(
        &mut sounding,
        plan,
        events
            .iter()
            .copied()
            .map(|event| (event.stamp_time().as_u64(), event.stamp_payload())),
    )
    .map_err(Schedule)?;

    let over_emitted = |event_index| {
        Schedule(SchedulePrepareError::Identity {
            event_index,
            source: IdentityError::ProducerOverEmitted {
                producer,
                admitted: HeldNoteCount::measured(capacity),
            },
        })
    };
    let mut open: OpenNotes<MixedNoteToken> =
        OpenNotes::new(capacity, crate::ir::StealingPolicy::None);
    let mut occupied = vec![false; span.indices().len()];
    let mut tokenized = Vec::with_capacity(events.len());
    for (event_index, event) in events.iter().copied().enumerate() {
        let now = event.stamp_time().as_u64();
        let unmatched = Schedule(SchedulePrepareError::UnmatchedExpression { event_index });
        let payload = match event.stamp_payload() {
            StampPayload::CrossingGate(_)
            | StampPayload::Controller(_)
            | StampPayload::SetParameter { .. } => {
                return Err(UnexpectedWriter { event_index });
            }
            StampPayload::NoteOn {
                note,
                velocity,
                articulation,
            } => {
                let NoteAddress { slot, key, .. } = note;
                crate::schedule::groups::check(&open, plan, producer, now, slot).map_err(
                    |source| {
                        Schedule(SchedulePrepareError::Identity {
                            event_index,
                            source,
                        })
                    },
                )?;
                let free = occupied.iter().position(|held| !held);
                let Some((cell, token)) =
                    free.and_then(|free| Some((free, MixedNoteToken(u16::try_from(free).ok()?))))
                else {
                    return Err(over_emitted(event_index));
                };
                if open.open_at(now, note, token) != Opened::Admitted {
                    return Err(over_emitted(event_index));
                }
                if let Some(held) = occupied.get_mut(cell) {
                    *held = true;
                }
                MixedCompiledPayload::On {
                    token,
                    slot,
                    key,
                    velocity,
                    articulation,
                }
            }
            StampPayload::NoteOff { note } => {
                let Closed::Paired(note) = open.close_at(now, note) else {
                    return Err(Schedule(SchedulePrepareError::UnmatchedRelease {
                        event_index,
                    }));
                };
                if let Some(held) = occupied.get_mut(note.tag.as_usize()) {
                    *held = false;
                }
                MixedCompiledPayload::Off(note.tag)
            }
            StampPayload::Expression { note, expression } => match open.find_at(now, note) {
                Some(note) => MixedCompiledPayload::Expression(note.tag, expression),
                None => return Err(unmatched),
            },
            StampPayload::Bend { note, cents } => match open.find_at(now, note) {
                Some(note) => MixedCompiledPayload::Bend(note.tag, cents),
                None => return Err(unmatched),
            },
        };
        tokenized.push(MixedCompiledEvent::new(
            EventEnvelope::new(epoch, event.stamp_time(), TimeSource::Compiled),
            payload,
        ));
    }
    Ok(MixedTokenized {
        events: tokenized,
        open: open.entries().into_iter().map(|note| note.tag).collect(),
    })
}
