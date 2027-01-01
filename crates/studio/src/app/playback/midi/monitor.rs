//! The MIDI reader samples the same consumed-frame counter as the UI keyboard.
//! Only activity reports cross the UI mailbox during a pattern loop.
use super::*;
use perty_engine::midi_input::Midi1Event;
use perty_project::{document::MidiChannelSelection, notes::NoteVelocity, sampling::UnitValue};
use std::sync::{Mutex, Weak};

type Target = (Weak<Press>, MidiChannelSelection);
#[derive(Clone, Default)]
#[must_use]
pub(in crate::app::playback) struct Destination(Arc<Mutex<State>>);
#[derive(Default)]
struct State {
    target: Option<Target>,
    pedals: BTreeSet<MidiChannel>,
}
impl State {
    fn sustain(&self, selection: MidiChannelSelection) -> bool {
        match selection {
            MidiChannelSelection::Omni {} => !self.pedals.is_empty(),
            MidiChannelSelection::Channel(ch) => self.pedals.contains(&ch),
        }
    }
}

impl Destination {
    pub(in crate::app::playback) fn update(&self, p: &Arc<Press>, snapshot: &ProjectSnapshot) {
        if let Source::Pattern(id, ..) = p.source {
            let target = snapshot
                .document()
                .data()
                .instruments
                .iter()
                .find(|i| i.id == id)
                .map(|i| (Arc::downgrade(p), i.performance.midi_channel));
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((_, channel)) = &target
                && let Source::Pattern(_, _, s) = &p.source
                && !s.is_taking()
            {
                s.controller(
                    CaptureSourceEvent::SustainPedal {
                        pressed: state.sustain(*channel),
                    },
                    p.output.as_deref(),
                );
            }
            state.target = target;
        }
    }

    pub(super) fn pedal(&self, channel: MidiChannel) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pedals
            .contains(&channel)
    }

    fn current(&self) -> Option<(Arc<Press>, MidiChannelSelection)> {
        let (p, ch) = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .target
            .clone()?;
        let p = p.upgrade()?;
        (!p.stopped()).then_some((p, ch))
    }
}

struct Pressed {
    latched: bool,
    channel: MidiChannel,
    key: MidiNote,
    slot: sequence::MidiSlot,
}

#[derive(Default)]
pub(super) struct Monitor {
    press: Weak<Press>,
    down: Vec<Pressed>,
}
impl Monitor {
    pub(super) fn deliver(
        &mut self,
        route: &Destination,
        message: Message,
    ) -> Result<Option<&'static str>, String> {
        let mode = if let Message::Control(ch, event) = message
            && let Some(mode) = Mode::from_event(event)
        {
            let mut state = route
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            mode.apply(ch, &mut state.pedals);
            Some((ch, mode, state.pedals.contains(&ch)))
        } else {
            None
        };
        let Some((p, channel)) = route.current() else {
            return Ok(None);
        };
        let Source::Pattern(_, _, s) = &p.source else {
            return Ok(None);
        };
        if !self.press.ptr_eq(&Arc::downgrade(&p)) {
            self.down.clear();
            self.press = Arc::downgrade(&p);
        }
        let device = p.output.as_deref();
        if let Some((ch, mode, pedal)) = mode {
            self.down.retain_mut(|held| {
                if held.channel == ch && mode.release(&mut held.latched, pedal && !s.is_taking()) {
                    s.midi(held.slot, held.key, None, device);
                    false
                } else {
                    true
                }
            });
        }
        let incoming =
            match message {
                Message::Key(input) => {
                    if let Midi1Event::KeyRelease { key, .. } = input.event() {
                        if let Some(idx) = self.down.iter().position(|d| {
                            !d.latched && d.channel == input.channel() && d.key == key
                        }) {
                            if !s.is_taking()
                                && route
                                    .0
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .pedals
                                    .contains(&input.channel())
                            {
                                self.down[idx].latched = true;
                                return Ok(Some("Sustained"));
                            }
                            let held = self.down.remove(idx);
                            s.midi(held.slot, key, None, device);
                            return Ok(Some("Key up"));
                        }
                        return Ok(None);
                    }
                    input.channel()
                }
                Message::Control(channel, _) => channel,
            };
        let selection = if s.is_taking() {
            s.frozen_channel
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .unwrap_or(channel)
        } else {
            channel
        };
        if matches!(selection,MidiChannelSelection::Channel(c) if c!=incoming) {
            return Ok(Some("Channel filtered"));
        }
        if device.is_none() && !s.is_taking() && matches!(message, Message::Key(_)) {
            return Ok(Some("Audio output off"));
        }
        match message {
            Message::Control(_, event) => {
                if matches!(mode, Some((_, Mode::Reset, _))) {
                    s.controller(
                        CaptureSourceEvent::SustainPedal {
                            pressed: route
                                .0
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .sustain(selection),
                        },
                        device,
                    );
                }
                let event = if matches!(event, CaptureSourceEvent::SustainPedal { .. }) {
                    CaptureSourceEvent::SustainPedal {
                        pressed: route
                            .0
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .sustain(selection),
                    }
                } else {
                    event
                };
                s.controller(event, device);
                Ok(Some("MIDI controller"))
            }
            Message::Key(input) => {
                let Midi1Event::NoteOn { key, velocity } = input.event() else {
                    return Ok(Some("Unsupported input"));
                };
                self.down.retain(|d| {
                    if d.latched && d.key == key && d.channel == incoming {
                        s.midi(d.slot, key, None, device);
                        false
                    } else {
                        true
                    }
                });
                let slot =
                    sequence::MidiSlot::available(|slot| self.down.iter().any(|d| d.slot == slot))
                        .ok_or("MIDI key capacity exceeded")?;
                let velocity = NoteVelocity::new(
                    UnitValue::try_from(velocity.as_f32()).map_err(|e| e.to_string())?,
                );
                self.down.push(Pressed {
                    latched: false,
                    channel: incoming,
                    key,
                    slot,
                });
                s.midi(slot, key, Some(velocity), device);
                Ok(Some("Pattern input"))
            }
        }
    }
    pub(super) fn reset(&self, route: &Destination) {
        route
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pedals
            .clear();
        if let Some((p, _)) = route.current()
            && let Source::Pattern(_, _, s) = &p.source
        {
            s.controller(
                CaptureSourceEvent::SustainPedal { pressed: false },
                p.output.as_deref(),
            );
        }
    }
    pub(super) fn lost(&self, route: &Destination) {
        if let Some((p, _)) = route.current()
            && let Source::Pattern(_, _, s) = &p.source
            && s.is_taking()
        {
            s.midi_lost();
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(p) = self.press.upgrade()
            && !p.stopped()
            && let Source::Pattern(_, _, s) = &p.source
        {
            for held in &self.down {
                s.midi(held.slot, held.key, None, p.output.as_deref());
            }
        }
    }
}

#[cfg(test)]
mod tests;
