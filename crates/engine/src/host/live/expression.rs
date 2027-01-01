//! Admit the whole message before writing any controller or voice.
use super::{
    AuditionOutcome, ConnectionGeneration, Entry, Held, LiveInputError, LiveInputStream,
    MidiChannel, SampleTime,
};
use crate::{
    controller::{ControllerKind, MidiCcNumber, NoteExpression},
    midi_input::Midi1Event,
    quantities::{Cents, NormalizedValue},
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
        let reset = matches!(event, Midi1Event::ResetControllers);
        // What the message writes to controller nodes, and to each voice that it addresses.
        let mut value = None;
        let mut bend = None;
        let mut pressure = None;
        match event {
            Midi1Event::PitchBend { value: position } => {
                value = Some(position);
                let cents = Cents::new(position.as_f32() * 200.0);
                bend = Some(cents.map_err(|_| LiveInputError::Configuration)?);
            }
            Midi1Event::Control { value: level, .. }
            | Midi1Event::ChannelPressure { value: level } => value = Some(level),
            Midi1Event::PolyPressure { value: level, .. } => pressure = Some(level),
            Midi1Event::ResetControllers => {
                bend = Some(Cents::ZERO);
                pressure = Some(NormalizedValue::ZERO);
            }
            _ => return Err(LiveInputError::Configuration),
        }
        let voice = |held: &Held| {
            (held.id.source == entry.id.source
                && held.channel == channel
                && match event {
                    Midi1Event::PolyPressure { key, .. } => held.key == key,
                    _ => true,
                })
            .then_some(held.identity)
            .flatten()
        };
        let owner = Some((entry.id.source, channel));
        let selected = |route: &Route| {
            if reset {
                route.owner == owner
            } else {
                matches_source(event, route.slot.kind())
            }
        };
        let voices = self
            .held
            .iter()
            .flatten()
            .filter_map(voice)
            .filter(|id| self.control.is_note_live(&self.ingress, *id))
            .count();
        let per_voice = usize::from(bend.is_some()) + usize::from(pressure.is_some());
        let routes = self.controllers.iter().filter(|r| selected(r)).count();
        if let Err(reason) = self.ingress.require_room(voices * per_voice + routes, 0) {
            return Ok(AuditionOutcome::Refused(reason));
        }
        for id in self.held.iter().flatten().filter_map(voice) {
            if !self.control.is_note_live(&self.ingress, id) {
                continue;
            }
            if let Some(cents) = bend {
                self.control.offer_bend(&mut self.ingress, at, id, cents)?;
            }
            if let Some(level) = pressure {
                self.control.offer_expression(
                    &mut self.ingress,
                    at,
                    id,
                    NoteExpression::Pressure(level),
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
        for route in self.controllers.iter_mut().filter(|r| selected(r)) {
            let change = route
                .slot
                .change(value)
                .map_err(|_| LiveInputError::Configuration)?;
            self.control
                .offer_controller(&mut self.ingress, at, change)?;
            route.owner = if reset { None } else { owner };
        }
        Ok(AuditionOutcome::Executed {
            epoch: self.epoch(),
            at,
        })
    }
}
