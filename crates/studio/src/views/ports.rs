//! Graph ports, shared by the module layout and cable endpoints.
use super::style::{FIRST_SOCKET, PITCH, SOCKET_INSET};
use pert_ui::{ColorRole, GeometryError, Point, Size};
use perty_project::authoring::presentation::PortDirection;

/// Local to a single frame. Project connections use the editor's stable addresses.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SocketIndex(u16);

impl TryFrom<usize> for SocketIndex {
    type Error = std::num::TryFromIntError;
    fn try_from(index: usize) -> Result<Self, Self::Error> {
        Ok(Self(u16::try_from(index)?))
    }
}

use perty_project::authoring::presentation::PortType;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signal {
    Audio,
    Control,
    Gate,
    Midi,
    Notes,
    Value,
}
impl From<PortType> for Signal {
    fn from(port: PortType) -> Self {
        match port {
            PortType::Audio => Self::Audio,
            PortType::Control => Self::Control,
            PortType::Gate => Self::Gate,
            PortType::Midi => Self::Midi,
        }
    }
}
impl Signal {
    pub fn native(self) -> Option<PortType> {
        Some(match self {
            Self::Audio => PortType::Audio,
            Self::Midi => PortType::Midi,
            Self::Control => PortType::Control,
            Self::Gate => PortType::Gate,
            Self::Notes | Self::Value => return None,
        })
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Notes => "notes",
            Self::Value => "value",
            Self::Audio => PortType::Audio.id(),
            Self::Control => PortType::Control.id(),
            Self::Gate => PortType::Gate.id(),
            Self::Midi => PortType::Midi.id(),
        }
    }
}

/// Keep the register's signal type intact through layout and cable rendering.
pub(super) trait SignalStyle {
    fn role(self) -> ColorRole;
    fn weight(self) -> f32;
    fn name(self) -> &'static str;
}

impl SignalStyle for Signal {
    fn role(self) -> ColorRole {
        match self {
            Self::Audio | Self::Notes => ColorRole::Primary,
            Self::Control | Self::Midi | Self::Value => ColorRole::Secondary,
            Self::Gate => ColorRole::Warning,
        }
    }

    /// A cable's stroke width before zoom.
    fn weight(self) -> f32 {
        match self {
            Self::Audio | Self::Notes => 2.5,
            Self::Control | Self::Gate | Self::Midi | Self::Value => 1.25,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Control => "Control",
            Self::Gate => "Gate",
            Self::Midi => "MIDI",
            Self::Notes => "Notes",
            Self::Value => "Value",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Port {
    pub direction: PortDirection,
    pub id: SocketIndex,
    pub signal: Signal,
}

/// A socket's key on its card, `in-cutoff_cv`.
pub(super) fn socket_key(side: PortDirection, name: &str) -> String {
    let side = match side {
        PortDirection::Input => "in",
        PortDirection::Output => "out",
    };
    format!("{side}-{name}")
}

/// Coordinates local to the module. Only placement depends on order within a side.
pub(super) fn socket(
    size: Size,
    ports: &[Port],
    port: Port,
    title_height: f32,
) -> Result<Point, GeometryError> {
    let preceding = ports
        .iter()
        .take_while(|p| **p != port)
        .filter(|p| p.direction == port.direction)
        .count();
    let y = title_height + FIRST_SOCKET + preceding as f32 * PITCH;
    let x = match port.direction {
        PortDirection::Input => SOCKET_INSET,
        PortDirection::Output => size.width() - SOCKET_INSET,
    };
    Point::new(x, y)
}
