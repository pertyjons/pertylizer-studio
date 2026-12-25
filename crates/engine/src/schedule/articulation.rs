//! Resolve a keyed producer's physical presses into the sounding instrument phrase.
use super::{CompiledEvent, CompiledPayload, PlanEvent, ScheduleStorageError, storage};
use crate::{
    controller::NoteExpression,
    plan::{CompiledPlan, NoteSlot},
    quantities::{MidiNote, Velocity},
    schedule::exact::notes::Articulation,
};
use std::borrow::Cow;

pub(super) trait KeyedEvent: Copy {
    fn same_time(self, other: Self) -> bool;
    fn payload(self) -> CompiledPayload;
    fn replace(self, payload: CompiledPayload) -> Self;
}
impl KeyedEvent for PlanEvent {
    fn same_time(self, other: Self) -> bool {
        self.position() == other.position()
    }
    fn payload(self) -> CompiledPayload {
        self.payload()
    }
    fn replace(self, payload: CompiledPayload) -> Self {
        Self::new(self.position(), payload)
    }
}
impl KeyedEvent for CompiledEvent {
    fn same_time(self, other: Self) -> bool {
        self.time() == other.time()
    }
    fn payload(self) -> CompiledPayload {
        self.payload()
    }
    fn replace(self, payload: CompiledPayload) -> Self {
        Self::new(self.time(), payload)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Press {
    slot: NoteSlot,
    key: MidiNote,
    velocity: Velocity,
    anchor: MidiNote,
    anchor_slot: NoteSlot,
    superseded: bool,
    last_release_expression: Option<usize>,
}

impl Press {
    fn attack(self) -> CompiledPayload {
        CompiledPayload::NoteOn {
            slot: self.slot,
            key: self.key,
            velocity: self.velocity,
        }
    }
    fn release(self) -> CompiledPayload {
        CompiledPayload::NoteOff {
            slot: self.anchor_slot,
            key: self.anchor,
        }
    }
    fn repitch(self) -> CompiledPayload {
        CompiledPayload::Expression {
            slot: self.anchor_slot,
            key: self.anchor,
            expression: NoteExpression::Legato {
                key: self.key,
                velocity: self.velocity,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        }
    }
}

pub(super) fn required(plan: &CompiledPlan) -> bool {
    plan.note_targets()
        .iter()
        .any(|target| target.articulation != Articulation::Polyphonic)
}

/// Sounding events and their physical-input indices. The borrowed polyphonic
/// fast path has an identity mapping and needs no index storage.
type Expansion<'a, E> = (Cow<'a, [E]>, Vec<usize>);

pub(super) fn expand<'a, E: KeyedEvent>(
    plan: &CompiledPlan,
    events: &'a [E],
) -> Result<Expansion<'a, E>, super::PhraseError> {
    if !required(plan) {
        return Ok((Cow::Borrowed(events), Vec::new()));
    }
    let mut held: Vec<Press> = storage::reserve(events.len(), "physical key presses")?;
    let capacity = events
        .len()
        .checked_mul(2)
        .ok_or(ScheduleStorageError::Layout)?;
    let mut output = storage::reserve(capacity, "articulated events")?;
    let mut origins = storage::reserve(capacity, "articulated origins")?;
    // Each release expression links to the previous expression on the same physical
    // press. A self-link marks a paired expression suppressed by a legato fallback.
    let mut releases = storage::filled(events.len(), None, "release expression origins")?;
    for (event_index, &event) in events.iter().enumerate() {
        let payload = event.payload();
        let mut emit = |p| {
            storage::push(&mut origins, event_index, "articulated origins")?;
            storage::push(&mut output, event.replace(p), "articulated events")
        };
        let (slot, key) = match payload {
            CompiledPayload::NoteOn { slot, key, .. }
            | CompiledPayload::NoteOff { slot, key }
            | CompiledPayload::Expression { slot, key, .. }
            | CompiledPayload::Bend { slot, key, .. } => (slot, key),
            _ => {
                emit(payload)?;
                continue;
            }
        };
        let mode = plan
            .note_targets()
            .get(slot.index())
            .filter(|_| slot.plan() == plan.id())
            .map_or(Articulation::Polyphonic, |target| target.articulation);
        if mode == Articulation::Polyphonic {
            emit(payload)?;
            continue;
        }
        let current = held
            .iter()
            .rposition(|p| plan.same_phrase_scope(p.slot, slot) && !p.superseded);
        if let CompiledPayload::NoteOn { velocity, .. } = payload {
            let mut press = Press {
                slot,
                key,
                velocity,
                anchor: key,
                anchor_slot: slot,
                superseded: false,
                last_release_expression: None,
            };
            if let Some(i) = current {
                if mode == Articulation::Legato {
                    press.anchor = held[i].anchor;
                    press.anchor_slot = held[i].anchor_slot;
                    emit(press.repitch())?;
                } else {
                    emit(held[i].release())?;
                    held[i].superseded = mode == Articulation::Unison;
                    emit(press.attack())?;
                }
            } else {
                emit(press.attack())?;
            }
            storage::push(&mut held, press, "physical key presses")?;
            continue;
        }
        let i = held
            .iter()
            .rposition(|p| p.slot == slot && p.key == key)
            .ok_or(super::PhraseError::Unmatched {
                event_index,
                slot,
                key,
            })?;
        let press = held[i];
        if matches!(payload, CompiledPayload::NoteOff { .. }) {
            held.remove(i);
            let recalled = held
                .iter()
                .rev()
                .find(|p| plan.same_phrase_scope(p.slot, slot) && !p.superseded);
            if mode == Articulation::Legato && (current != Some(i) || recalled.is_some()) {
                let mut index = press.last_release_expression;
                while let Some(previous) = index {
                    if !event.same_time(events[previous]) {
                        break;
                    }
                    index = releases[previous].replace(previous);
                }
            }
            if current != Some(i) {
                continue;
            }
            match (mode, recalled) {
                (Articulation::Legato, Some(next)) => emit(next.repitch())?,
                (_, next) => {
                    emit(press.release())?;
                    if let Some(next) = next {
                        emit(next.attack())?;
                    }
                }
            }
        } else if current == Some(i) {
            match payload {
                CompiledPayload::Expression { expression, .. } => {
                    if mode == Articulation::Legato
                        && matches!(expression, NoteExpression::ReleaseVelocity(_))
                    {
                        releases[event_index] =
                            held[i].last_release_expression.replace(event_index);
                    }
                    emit(CompiledPayload::Expression {
                        slot: press.anchor_slot,
                        key: press.anchor,
                        expression,
                    })?
                }
                CompiledPayload::Bend { cents, .. } => emit(CompiledPayload::Bend {
                    slot: press.anchor_slot,
                    key: press.anchor,
                    cents,
                })?,
                _ => {}
            }
        }
    }
    let mut retained = 0;
    for (index, input) in origins.iter().copied().enumerate() {
        if releases[input] != Some(input) {
            output[retained] = output[index];
            retained += 1;
        }
    }
    output.truncate(retained);
    origins.retain(|&input| releases[input] != Some(input));
    Ok((Cow::Owned(output), origins))
}
