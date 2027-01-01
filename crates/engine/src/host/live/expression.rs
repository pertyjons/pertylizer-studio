//! Admit the whole message before writing any controller or voice.
use super::{
    AuditionOutcome, ConnectionGeneration, Entry, Held, LiveInputError, LiveInputStream,
    MidiChannel, SampleTime,
};
use crate::{
    controller::{ControllerKind, MidiCcNumber, NoteExpression},
    midi_input::Midi1Event,
    quantities::Cents,
};

pub(super) struct Route {
    slot: crate::controller::ControllerSlot,
    owner: Option<(ConnectionGeneration, MidiChannel)>,
}
impl Route {
    pub(super) const fn new(slot: crate::controller::ControllerSlot) -> Self {
        Self { slot, owner: None }
    }
}

fn matches_source(event: Midi1Event, kind: ControllerKind) -> bool {
    match (event, kind) {
        (Midi1Event::PitchBend { .. }, ControllerKind::PitchBend)
        | (Midi1Event::ChannelPressure { .. }, ControllerKind::Aftertouch)
        | (
            Midi1Event::Control {
                number: MidiCcNumber::MOD_WHEEL,
                ..
            },
            ControllerKind::ModWheel,
        ) => true,
        (Midi1Event::Control { number, .. }, ControllerKind::MidiCc(cc)) => number == cc,
        _ => false,
    }
}

impl LiveInputStream {
    pub(super) fn expression(
        &mut self,
        entry: Entry,
        at: SampleTime,
        port: usize,
    ) -> Result<AuditionOutcome, LiveInputError> {
        let event = entry.input.event();
        let channel = entry.input.channel();
        let value = match event {
            Midi1Event::PitchBend { value }
            | Midi1Event::Control { value, .. }
            | Midi1Event::ChannelPressure { value } => Some(value),
            Midi1Event::PolyPressure { .. } | Midi1Event::ResetControllers => None,
            _ => return Err(LiveInputError::Configuration),
        };
        let voice = |held: &Held| {
            (held.id.source == entry.id.source
                && held.channel == channel
                && match event {
                    Midi1Event::PitchBend { .. } | Midi1Event::ResetControllers => true,
                    Midi1Event::PolyPressure { key, .. } => held.key == key,
                    _ => false,
                })
            .then_some(held.identity)
            .flatten()
        };
        let owner = Some((entry.id.source, channel));
        let selected = |route: &Route| {
            if matches!(event, Midi1Event::ResetControllers) {
                route.owner == owner
            } else {
                matches_source(event, route.slot.kind())
            }
        };
        let slots = self.controllers.iter().filter(|s| selected(s));
        let reset = matches!(event, Midi1Event::ResetControllers);
        let count = self
            .held
            .iter()
            .flatten()
            .filter_map(voice)
            .filter(|id| self.control.is_note_live(&self.ingress, *id))
            .count()
            * if reset { 2 } else { 1 }
            + slots.count();
        if let Err(reason) = self.ingress.check_expression_room(count) {
            return Ok(AuditionOutcome::Refused(reason));
        }
        let bend = if let Midi1Event::PitchBend { value } = event {
            Some(Cents::new(value.as_f32() * 200.0).map_err(|_| LiveInputError::Configuration)?)
        } else if reset {
            Some(Cents::ZERO)
        } else {
            None
        };
        for id in self.held.iter().flatten().filter_map(voice) {
            if !self.control.is_note_live(&self.ingress, id) {
                continue;
            }
            if let Some(cents) = bend {
                self.control.offer_bend(&mut self.ingress, at, id, cents)?;
                if reset {
                    self.control.offer_expression(
                        &mut self.ingress,
                        at,
                        id,
                        NoteExpression::Pressure(crate::quantities::NormalizedValue::ZERO),
                    )?;
                }
            } else if let Midi1Event::PolyPressure { value, .. } = event {
                self.control.offer_expression(
                    &mut self.ingress,
                    at,
                    id,
                    NoteExpression::Pressure(value),
                )?;
            }
        }
        if let Some(cents) = bend {
            *self
                .sources
                .get_mut(port)
                .and_then(|s| s.bend.get_mut(channel.as_index()))
                .ok_or(LiveInputError::Configuration)? = cents;
        }
        for route in self.controllers.iter_mut().filter(|s| selected(s)) {
            let change = route
                .slot
                .change(value)
                .map_err(|_| LiveInputError::Configuration)?;
            self.control
                .offer_controller(&mut self.ingress, at, change)?;
            route.owner = if value.is_some() { owner } else { None };
        }
        Ok(AuditionOutcome::Executed {
            epoch: self.epoch(),
            at,
        })
    }
}
