//! ALSA Sequencer frames MIDI messages. Only this worker reads the nonblocking port.
use super::*;
use alsa::seq::{
    Addr, ClientIter, Connect, EvNote, Event, EventType, PortCap, PortIter, PortSubscribe,
    PortType, Seq,
};
use std::time::Duration;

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
        let mut last: Option<Pending> = None;
        while !stop.load(Ordering::Acquire) {
            let event = match input.event_input() {
                Ok(event) => event,
                Err(error)
                    if std::io::Error::from_raw_os_error(error.errno()).kind()
                        == std::io::ErrorKind::WouldBlock =>
                {
                    std::thread::park_timeout(Duration::from_millis(1));
                    continue;
                }
                Err(error)
                    if std::io::Error::from_raw_os_error(error.errno()).kind()
                        == std::io::ErrorKind::Interrupted =>
                {
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            };
            if event.get_type() == EventType::PortUnsubscribed
                && event.get_data::<Connect>() == Some(self.route)
            {
                return Err("MIDI device disconnected".into());
            }
            if event.get_source() != self.route.sender {
                continue;
            }
            if let Some(mut note) = decode(&event, &mut counts) {
                note.monitored = monitor.deliver(destination, note.input)?;
                let previous = last.take();
                if let Message::Control(_, event) = note.input
                    && note.monitored.is_none()
                {
                    if let Some(message) = expression(event) {
                        if Mode::from_event(event).is_none()
                            && let Some(ref pending) = previous
                            && let Some(value) = pending
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .as_mut()
                        {
                            sequence::merge(value, message);
                            last = Some(pending.clone());
                            continue;
                        }
                        note.pending = Some(Arc::new(std::sync::Mutex::new(Some(vec![message]))));
                        if Mode::from_event(event).is_none() {
                            last = note.pending.clone();
                        }
                    } else if Mode::from_event(event).is_none() {
                        continue;
                    }
                }
                if let Message::Key(key) = note.input {
                    note.pedal = destination.pedal(key.channel());
                    if note.monitored.is_none()
                        && matches!(
                            key.event(),
                            perty_engine::midi_input::Midi1Event::NoteOn { .. }
                        )
                    {
                        note.controls = destination.controls();
                    }
                }
                let monitored = note.monitored.is_some();
                match events.send(note) {
                    Ok(()) => {}
                    Err(pert_ui::SendError::Closed(_)) => break,
                    Err(pert_ui::SendError::Full(_)) if monitored => continue,
                    Err(pert_ui::SendError::Full(_)) => return Err("MIDI input full".into()),
                }
            }
        }
        Ok(())
    }
}

fn decode(event: &Event<'_>, counts: &mut Counts) -> Option<Note> {
    let status = match event.get_type() {
        EventType::Controller
        | EventType::Pitchbend
        | EventType::Chanpress
        | EventType::Keypress => {
            let Some(input) = control(event) else {
                counts.invalid = counts.invalid.saturating_add(1);
                return None;
            };
            return Some(Note {
                controls: Vec::new(),
                pending: None,
                pedal: false,
                monitored: None,
                input,
                at: Instant::now(),
                counts: *counts,
            });
        }
        EventType::Noteon => 0x90,
        EventType::Noteoff => 0x80,
        _ => {
            counts.unsupported = counts.unsupported.saturating_add(1);
            return None;
        }
    };
    let data = event.get_data::<EvNote>()?;
    if data.channel < 16
        && let Ok(input) = Midi1Input::from_bytes([status | data.channel, data.note, data.velocity])
    {
        return Some(Note {
            controls: Vec::new(),
            pending: None,
            pedal: false,
            monitored: None,
            input: Message::Key(input),
            at: std::time::Instant::now(),
            counts: *counts,
        });
    }
    counts.invalid = counts.invalid.saturating_add(1);
    None
}

#[cfg(test)]
mod tests;

fn control(event: &Event<'_>) -> Option<Message> {
    let (channel, status, data1, data2) = if event.get_type() == EventType::Keypress {
        let d = event.get_data::<EvNote>()?;
        (d.channel, 0xa0, d.note, d.velocity)
    } else {
        let d = event.get_data::<alsa::seq::EvCtrl>()?;
        match event.get_type() {
            EventType::Controller => (
                d.channel,
                0xb0,
                u8::try_from(d.param).ok()?,
                u8::try_from(d.value).ok()?,
            ),
            EventType::Chanpress => (d.channel, 0xd0, u8::try_from(d.value).ok()?, 0),
            EventType::Pitchbend => {
                let raw = d.value.checked_add(8192)?;
                (
                    d.channel,
                    0xe0,
                    u8::try_from(raw & 127).ok()?,
                    u8::try_from(raw >> 7).ok()?,
                )
            }
            _ => return None,
        }
    };
    if data1 > 127 || data2 > 127 {
        return None;
    }
    let ch = MidiChannel::from_zero_based(channel).ok()?;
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
    Some(Message::Control(ch, event))
}
