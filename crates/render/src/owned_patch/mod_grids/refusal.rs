//! Why a Mod Grid cannot run, and which of its modules the reason belongs to.
use super::*;
use perty_project::identity::GraphId;

/// One reason that Mod Grid lowering refuses the authored graph.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ModGridRefusal {
    #[error("cannot change one track that shares its instrument with other tracks")]
    SharedInstrument { track: TrackId },
    #[error("points at a track that does not play an instrument")]
    NotInstrumentTrack,
    #[error("follows the assigned track, but this grid is global")]
    NoAssignedTrack,
    #[error("cannot modulate track pitch yet")]
    TrackPitch,
    #[error("cannot modulate {0} on this destination")]
    Parameter(Box<str>),
    #[error("points at something that does not play in the arrangement")]
    Destination,
    #[error("listens to something that does not play in the arrangement")]
    TapSource,
    #[error("needs a master volume of at most +6 dB")]
    MasterVolume,
    #[error("combines values too small to play exactly")]
    TinyValue,
    #[error("cannot run in a Mod Grid yet")]
    ModuleKind,
    #[error("cannot use a grid seed")]
    Seed,
    #[error("cannot follow the bar in a song that changes meter")]
    MeterChange,
    #[error("can only listen to all MIDI channels")]
    MidiChannel,
    #[error("has no playable output named {}", .0.as_str())]
    Output(PortKey),
    #[error("has no playable input named {}", .0.as_str())]
    Input(PortKey),
    #[error("needs an Audio Tap connected to {}", .0.as_str())]
    AudioInput(PortKey),
    #[error(
        "plays only in the arrangement. Pattern loops and single instruments cannot be played with it"
    )]
    ArrangementOnly,
}

/// A refusal that has not met its module yet, or a failure that has none.
pub(super) enum LowerError {
    Refused(ModGridRefusal),
    Fault(Fault),
}

pub(super) type Lowered<T> = std::result::Result<T, LowerError>;

impl From<ModGridRefusal> for LowerError {
    fn from(refusal: ModGridRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl<E: Into<Fault>> From<E> for LowerError {
    fn from(error: E) -> Self {
        Self::Fault(error.into())
    }
}

impl LowerError {
    pub(super) fn at(self, graph: GraphId, node: NodeId) -> Fault {
        match self {
            Self::Refused(refusal) => Fault::ModGrid {
                graph,
                node: Some(node),
                refusal,
            },
            Self::Fault(fault) => fault,
        }
    }
}
