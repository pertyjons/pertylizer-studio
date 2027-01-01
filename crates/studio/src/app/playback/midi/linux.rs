//! ALSA Sequencer frames MIDI messages. Only this worker reads the nonblocking port.
use super::*;
use alsa::seq::{
    Addr, ClientIter, Connect, EvCtrl, EvNote, Event, EventType, PortCap, PortIter, PortSubscribe,
    PortType, Seq,
};
use perty_engine::midi_input::{Midi1Event, Midi1Input};
use perty_project::sampling::UnitValue;
use std::io::ErrorKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Port {
    address: Addr,
    pub(super) label: String,
}

impl Port {
    fn read(seq: &Seq, address: Addr) -> Result<Self, alsa::Error> {
        let client = seq.get_any_client_info(address.client)?;
        let port = seq.get_any_port_info(address)?;
        Ok(Self {
            address,
            label: format!(
                "{}:{} · {} · {}",
                address.client,
                address.port,
                client.get_name()?,
                port.get_name()?
            ),
        })
    }
}

pub(super) fn ports() -> Result<Vec<Port>, alsa::Error> {
    let seq = Seq::open(None, None, true)?;
    let mut list = Vec::new();
    for client in ClientIter::new(&seq).filter(|c| c.get_client() != 0) {
        for p in PortIter::new(&seq, client.get_client()) {
            let caps = p.get_capability();
            if caps.contains(PortCap::READ | PortCap::SUBS_READ)
                && !caps.contains(PortCap::NO_EXPORT)
            {
                list.push(Port::read(&seq, p.addr())?);
            }
        }
    }
    Ok(list)
}

pub(super) struct Reader {
    seq: Seq,
    route: Connect,
}

impl Reader {
    pub(super) fn open(port: &Port) -> Result<Self, Box<dyn std::error::Error>> {
        let seq = Seq::open(None, None, true)?;
        seq.set_client_name(c"Pertylizer Studio")?;
        let dest = Addr {
            client: seq.client_id()?,
            port: seq.create_simple_port(c"MIDI In", PortCap::WRITE, PortType::APPLICATION)?,
        };
        let sub = PortSubscribe::empty()?;
        sub.set_sender(port.address);
        sub.set_dest(dest);
        seq.subscribe_port(&sub)?;
        if Port::read(&seq, port.address)? != *port {
            return Err("The MIDI port changed. Refresh the list.".into());
        }
        Ok(Self {
            seq,
            route: Connect {
                sender: port.address,
                dest,
            },
        })
    }

    pub(super) fn run(
        self,
        stop: &AtomicBool,
        events: &pert_ui::UiSender<Note>,
        destination: &Destination,
        monitor: &mut monitor::Monitor,
    ) -> Result<(), String> {
        let mut input = self.seq.input();
        let mut counts = Counts::default();
        // The last controllers that were sent, while nothing has come after them.
        let mut last: Option<Pending> = None;
        while !stop.load(Ordering::Acquire) {
            let event = match input.event_input() {
                Ok(event) => event,
                Err(error) => match std::io::Error::from_raw_os_error(error.errno()).kind() {
                    ErrorKind::WouldBlock => {
                        std::thread::park_timeout(Duration::from_millis(1));
                        continue;
                    }
                    ErrorKind::Interrupted => continue,
                    _ => return Err(error.to_string()),
                },
            };
            if event.get_type() == EventType::PortUnsubscribed
                && event.get_data::<Connect>() == Some(self.route)
            {
                return Err("MIDI device disconnected".into());
            }
            if event.get_source() != self.route.sender {
                continue;
            }
            let Some(message) = decode(&event, &mut counts) else {
                continue;
            };
            let at = Instant::now();
            let monitored = monitor.deliver(destination, message)?;
            let previous = last.take();
            let delivery = match (monitored, message) {
                (Some(report), _) => Delivery::Report(report),
                (None, Message::Key(edge)) => Delivery::Key {
                    edge,
                    pedal: destination.pedal(edge.channel),
                    controls: if edge.velocity.is_some() {
                        destination.controls()
                    } else {
                        Vec::new()
                    },
                },
                (None, Message::Control(channel, event)) => {
                    let mode = destination.mode(channel, event);
                    let message = expression(event);
                    if mode.is_none() {
                        let Some(message) = message else {
                            continue;
                        };
                        if let Some(pending) = previous
                            && pending.merge(message)
                        {
                            last = Some(pending);
                            continue;
                        }
                    }
                    let pending = message.map(Pending::new);
                    if mode.is_none() {
                        last.clone_from(&pending);
                    }
                    Delivery::Control {
                        channel,
                        mode,
                        pending,
                    }
                }
            };
            let note = Note {
                delivery,
                at,
                counts,
            };
            match events.send(note) {
                Ok(()) => {}
                Err(pert_ui::SendError::Closed(_)) => break,
                // The loop has the message. Only its report is lost.
                Err(pert_ui::SendError::Full(_)) if monitored.is_some() => {}
                Err(pert_ui::SendError::Full(_)) => return Err("MIDI input full".into()),
            }
        }
        Ok(())
    }
}

fn decode(event: &Event<'_>, counts: &mut Counts) -> Option<Message> {
    let message = match event.get_type() {
        EventType::Noteon => key(event, 0x90),
        EventType::Noteoff => key(event, 0x80),
        EventType::Controller
        | EventType::Pitchbend
        | EventType::Chanpress
        | EventType::Keypress => control(event),
        _ => {
            counts.unsupported = counts.unsupported.saturating_add(1);
            return None;
        }
    };
    if message.is_none() {
        counts.invalid = counts.invalid.saturating_add(1);
    }
    message
}

fn key(event: &Event<'_>, status: u8) -> Option<Message> {
    let data = event.get_data::<EvNote>()?;
    let channel = MidiChannel::from_zero_based(data.channel).ok()?;
    let input = Midi1Input::from_bytes([status | data.channel, data.note, data.velocity]).ok()?;
    let (key, velocity) = match input.event() {
        Midi1Event::NoteOn { key, velocity } => {
            let velocity = UnitValue::try_from(velocity.as_f32()).ok()?;
            (key, Some(NoteVelocity::new(velocity)))
        }
        Midi1Event::KeyRelease { key, .. } => (key, None),
        _ => return None,
    };
    Some(Message::Key(KeyEdge {
        channel,
        key,
        velocity,
    }))
}

fn control(event: &Event<'_>) -> Option<Message> {
    let byte = |value: i32| u8::try_from(value).ok().filter(|byte| *byte <= 127);
    let (channel, status, data1, data2) = if event.get_type() == EventType::Keypress {
        let data = event.get_data::<EvNote>()?;
        let pressure = byte(data.velocity.into())?;
        (data.channel, 0xa0, byte(data.note.into())?, pressure)
    } else {
        let data = event.get_data::<EvCtrl>()?;
        let (status, data1, data2) = match event.get_type() {
            EventType::Controller => {
                let number = byte(i32::try_from(data.param).ok()?)?;
                (0xb0, number, byte(data.value)?)
            }
            EventType::Chanpress => (0xd0, byte(data.value)?, 0),
            EventType::Pitchbend => {
                let raw = data.value.checked_add(8192)?;
                (0xe0, byte(raw & 127)?, byte(raw >> 7)?)
            }
            _ => return None,
        };
        (data.channel, status, data1, data2)
    };
    let event = if status == 0xb0 && data1 == 64 {
        CaptureSourceEvent::SustainPedal {
            pressed: data2 >= 64,
        }
    } else {
        CaptureSourceEvent::UnsupportedMidi {
            status: status | channel,
            data1,
            data2,
        }
    };
    let channel = MidiChannel::from_zero_based(channel).ok()?;
    Some(Message::Control(channel, event))
}

#[cfg(test)]
mod tests;
