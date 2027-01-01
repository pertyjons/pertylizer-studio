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
    ) -> Result<(), String> {
        let mut input = self.seq.input();
        let mut counts = Counts::default();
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
            if let Some(note) = decode(&event, &mut counts) {
                match events.send(note) {
                    Ok(()) => {}
                    Err(pert_ui::SendError::Closed(_)) => break,
                    Err(pert_ui::SendError::Full(_)) => return Err("MIDI input full".into()),
                }
            }
        }
        Ok(())
    }
}

fn decode(event: &Event<'_>, counts: &mut Counts) -> Option<Note> {
    let status = match event.get_type() {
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
            input,
            at: std::time::Instant::now(),
            counts: *counts,
        });
    }
    counts.invalid = counts.invalid.saturating_add(1);
    None
}

#[cfg(test)]
mod tests;
