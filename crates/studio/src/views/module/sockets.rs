//! Socket labels, cable counts and tooltips shared by graph editors.
use super::ModuleType;
use crate::{
    document::Error,
    views::{
        module_frame::Socket as Shown,
        outline::OutlineContent,
        ports::{Port, SignalStyle, SocketIndex, socket_key},
    },
};
use perty_project::authoring::presentation::PortValueDomain;

/// A socket a card draws: one its type declares, or one kept from a cable
/// whose name the type does not declare.
pub(in crate::views) struct Socket {
    pub name: String,
    pub port: Port,
    pub text: Option<super::spec::PortSpec>,
}

impl ModuleType {
    /// The sockets a type declares, in its table's order.
    pub(in crate::views) fn sockets(&self) -> Result<Vec<Socket>, Error> {
        self.ports
            .iter()
            .enumerate()
            .map(|(index, text)| {
                Ok(Socket {
                    name: text.key.to_owned(),
                    port: Port {
                        direction: text.direction,
                        id: SocketIndex::try_from(index)?,
                        signal: text.signal,
                    },
                    text: Some(*text),
                })
            })
            .collect()
    }
}

impl Socket {
    pub(in crate::views) fn row(&self, count: usize) -> OutlineContent {
        OutlineContent::Socket {
            label: self
                .text
                .map_or(self.name.as_str(), |text| text.name)
                .to_owned(),
            status: if count == 0 {
                "Free".into()
            } else {
                count_cables(count)
            },
        }
    }
    pub(in crate::views) fn shown(&self, count: usize) -> Shown {
        let label = self.text.map_or(self.name.as_str(), |text| text.short_name);
        let help = self.text.map_or_else(
            || {
                format!(
                    "{} — Not a socket of this type. Kept from the project.",
                    self.name
                )
            },
            |text| {
                format!(
                    "{} — {} {} · {}",
                    text.name,
                    text.description,
                    self.port.signal.name(),
                    text.domain,
                )
            },
        );
        Shown {
            key: socket_key(self.port.direction, &self.name),
            port: self.port,
            label: label.to_owned(),
            help: format!("{help} · {}", count_cables(count)),
            connected: count != 0,
        }
    }
}

/// What a socket's values mean, for its tooltip.
pub(super) fn values(domain: PortValueDomain) -> &'static str {
    match domain {
        PortValueDomain::Audio => "audio",
        PortValueDomain::Control => "control",
        PortValueDomain::Unipolar => "0 to 1",
        PortValueDomain::Bipolar => "−1 to 1",
        PortValueDomain::Gate => "gate, high above 0.5",
        PortValueDomain::Octaves => "octaves",
        PortValueDomain::Semitones => "semitones",
        PortValueDomain::SidFrequencyRegisterOffset => "frequency register steps",
        PortValueDomain::SidPulseWidthRegisterOffset => "pulse width register steps",
        PortValueDomain::Midi => "MIDI",
    }
}

fn count_cables(count: usize) -> String {
    match count {
        1 => "1 cable".into(),
        n => format!("{n} cables"),
    }
}
