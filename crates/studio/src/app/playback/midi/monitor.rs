//! The MIDI reader samples the same consumed-frame counter as the UI keyboard.
//! Only activity reports cross the UI mailbox during a pattern loop.
use super::*;
use sequence::{MidiSlot, Sequence};

/// Where the reader delivers, and the pedals and controllers of the input, which also hold
/// for what starts later.
#[derive(Clone, Default)]
#[must_use]
pub(in crate::app::playback) struct Destination(Arc<Mutex<State>>);
#[derive(Default)]
struct State {
    target: Option<Target>,
    pedals: BTreeSet<MidiChannel>,
    controls: Vec<MidiExpression>,
}
impl State {
    fn current(&self) -> Option<(Arc<Press>, MidiChannelSelection)> {
        let (press, selection) = self.target.as_ref()?;
        let press = press.upgrade()?;
        (!press.stopped()).then_some((press, *selection))
    }

    /// Follows the pedals and controllers, also while nothing plays. Returns a channel mode,
    /// with whether the pedal is down after it.
    fn track(&mut self, channel: MidiChannel, event: CaptureSourceEvent) -> Option<(Mode, bool)> {
        if let Some(control) = expression(event)
            && control.persistent()
        {
            if control.is_reset() {
                self.controls.retain(|earlier| !control.replaces(*earlier));
            } else {
                sequence::merge(&mut self.controls, control);
            }
        }
        let mode = Mode::from_event(event)?;
        mode.apply(channel, &mut self.pedals);
        Some((mode, self.pedals.contains(&channel)))
    }

    fn restore(&self, sequence: &Sequence, selection: MidiChannelSelection) {
        for &message in &self.controls {
            if selection.accepts(message.channel()) && !sequence.live_expression(message) {
                // The worker has already queued an overflow warning or is still catching up.
                break;
            }
        }
    }

    fn sustain(&self, selection: MidiChannelSelection) -> CaptureSourceEvent {
        CaptureSourceEvent::SustainPedal {
            pressed: self
                .pedals
                .iter()
                .any(|channel| selection.accepts(*channel)),
        }
    }
}

impl Destination {
    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.0)
    }

    /// Gives the loop its controllers back after a take.
    pub(in crate::app::playback) fn resume(&self) {
        let state = self.state();
        if let Some((press, selection)) = state.current()
            && let Some(sequence) = press.source.sequence()
        {
            state.restore(sequence, selection);
        }
    }

    pub(in crate::app::playback) fn update(&self, press: &Arc<Press>, snapshot: &ProjectSnapshot) {
        let Source::Pattern(id, _, sequence) = &press.source else {
            return;
        };
        let instruments = &snapshot.document().data().instruments;
        let instrument = instruments.iter().find(|i| i.id == *id);
        let selection = instrument.map(|i| i.performance.midi_channel);
        let target = Arc::downgrade(press);
        let mut state = self.state();
        if let Some(selection) = selection
            && !sequence.is_taking()
        {
            let same = (state.target.as_ref()).is_some_and(|(old, _)| old.ptr_eq(&target));
            if !same {
                state.restore(sequence, selection);
            }
            sequence.controller(state.sustain(selection), press.output.as_deref());
        }
        state.target = selection.map(|selection| (target, selection));
    }

    /// The channels that the loop takes its keys from.
    pub(in crate::app::playback) fn channel(&self) -> Option<MidiChannelSelection> {
        Some(self.state().target.as_ref()?.1)
    }

    pub(super) fn controls(&self) -> Vec<MidiExpression> {
        self.state().controls.clone()
    }
    /// The channel mode of an event, with whether the pedal is down after it.
    pub(super) fn mode(
        &self,
        channel: MidiChannel,
        event: CaptureSourceEvent,
    ) -> Option<(Mode, bool)> {
        Some((Mode::from_event(event)?, self.pedal(channel)))
    }
    pub(super) fn pedal(&self, channel: MidiChannel) -> bool {
        self.state().pedals.contains(&channel)
    }
}

/// The loop that takes a message.
struct Playing<'a> {
    sequence: &'a Sequence,
    device: Option<&'a output::Gate>,
    selection: MidiChannelSelection,
}
impl Playing<'_> {
    fn release(&self, held: &Hold<MidiSlot>) {
        self.sequence.midi(held.target, held.key, None, self.device);
    }

    /// Tells the take, and the keys that sound, of a pedal or a controller.
    fn control(
        &self,
        channel: MidiChannel,
        event: CaptureSourceEvent,
        pedal: CaptureSourceEvent,
    ) -> Result<&'static str, String> {
        let mode = Mode::from_event(event);
        let accepted = self.selection.accepts(channel);
        if accepted {
            // The pedals of all selected channels count as one.
            if matches!(mode, Some(Mode::Sustain(_) | Mode::Reset)) {
                self.sequence.controller(pedal, self.device);
            }
            if !matches!(mode, Some(Mode::Sustain(_))) {
                self.sequence.controller(event, self.device);
            }
        }
        // A reset also ends what came before the instrument selected another channel.
        if (accepted || mode == Some(Mode::Reset))
            && let Some(message) = expression(event)
            && !self.sequence.live_expression(message)
        {
            return Err("MIDI controller queue full".into());
        }
        Ok(if accepted {
            "MIDI controller"
        } else {
            "Channel filtered"
        })
    }
}

#[derive(Default)]
pub(super) struct Monitor {
    press: Weak<Press>,
    down: Holds<MidiSlot>,
}
impl Monitor {
    /// Plays a message over the loop, and says what it did. Returns none when it belongs to
    /// a preview instead.
    pub(super) fn deliver(
        &mut self,
        route: &Destination,
        message: Message,
    ) -> Result<Option<&'static str>, String> {
        let mode = match message {
            Message::Key(_) => None,
            Message::Control(channel, event) => route.state().track(channel, event),
        };
        let Some((press, selection)) = route.state().current() else {
            return Ok(None);
        };
        let Some(sequence) = press.source.sequence() else {
            return Ok(None);
        };
        if !self.press.ptr_eq(&Arc::downgrade(&press)) {
            self.down.0.clear();
            self.press = Arc::downgrade(&press);
        }
        let armed = if sequence.is_taking() {
            sequence.armed_channel()
        } else {
            None
        };
        let playing = Playing {
            sequence,
            device: press.output.as_deref(),
            selection: armed.unwrap_or(selection),
        };
        match message {
            Message::Control(channel, event) => {
                if let Some((mode, pedal)) = mode {
                    sequence.monitor.barrier();
                    let pedal = pedal && !sequence.is_taking();
                    while let Some(held) = self.down.take_ended(channel, mode, pedal) {
                        playing.release(&held);
                    }
                }
                let pedal = route.state().sustain(playing.selection);
                playing.control(channel, event, pedal).map(Some)
            }
            Message::Key(KeyEdge {
                channel,
                key,
                velocity: Some(velocity),
            }) => self.press(&playing, channel, key, velocity).map(Some),
            Message::Key(KeyEdge { channel, key, .. }) => {
                let pedal = route.pedal(channel) && !sequence.is_taking();
                Ok(self.release(&playing, channel, key, pedal))
            }
        }
    }

    fn press(
        &mut self,
        playing: &Playing<'_>,
        channel: MidiChannel,
        key: MidiNote,
        velocity: NoteVelocity,
    ) -> Result<&'static str, String> {
        if !playing.selection.accepts(channel) {
            return Ok("Channel filtered");
        }
        if playing.device.is_none() && !playing.sequence.is_taking() {
            return Ok("Audio output off");
        }
        while let Some(held) = self.down.take_latched(channel, key) {
            playing.release(&held);
        }
        let used = |lane| self.down.0.iter().any(|held| held.target.lane == lane);
        let slot = MidiSlot::available(channel, used).ok_or("MIDI key capacity exceeded")?;
        self.down.0.push(Hold {
            channel,
            key,
            latched: false,
            target: slot,
        });
        playing
            .sequence
            .midi(slot, key, Some(velocity), playing.device);
        Ok("Pattern input")
    }

    fn release(
        &mut self,
        playing: &Playing<'_>,
        channel: MidiChannel,
        key: MidiNote,
        pedal: bool,
    ) -> Option<&'static str> {
        let index = self.down.pressed(channel, key)?;
        if pedal {
            self.down.0[index].latched = true;
            return Some("Sustained");
        }
        playing.release(&self.down.0.remove(index));
        Some("Key up")
    }

    pub(super) fn reset(&self, route: &Destination) {
        let mut state = route.state();
        state.controls.clear();
        state.pedals.clear();
        let current = state.current();
        drop(state);
        if let Some((press, _)) = current
            && let Some(sequence) = press.source.sequence()
        {
            sequence.monitor.reset_expression();
            sequence.controller(
                CaptureSourceEvent::SustainPedal { pressed: false },
                press.output.as_deref(),
            );
        }
    }
    pub(super) fn lost(&self, route: &Destination) {
        let current = route.state().current();
        if let Some((press, _)) = current
            && let Some(sequence) = press.source.sequence()
            && sequence.is_taking()
        {
            sequence.midi_lost();
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(press) = self.press.upgrade()
            && !press.stopped()
            && let Some(sequence) = press.source.sequence()
        {
            for held in &self.down.0 {
                sequence.midi(held.target, held.key, None, press.output.as_deref());
            }
        }
    }
}

#[cfg(test)]
mod tests;
