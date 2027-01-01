//! The parameters that can change during playback.
use super::*;

/// Quantum-rate send parameter controllable live without recompilation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SendParameter {
    Level,
}

/// Stable authored address for a live-controllable quantum-rate parameter.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum LiveParameterTarget {
    /// Authored node parameter addressed by `NodeId` and canonical field path
    /// (for example `"/resonance"`, `"/level"`, `"/parameters/0"`).
    NodeField { node: NodeId, path: String },
    /// Track performance mix (`Volume` or `Pan`; `Mute` is sample-rate and uses plan swap).
    TrackMix {
        track: TrackId,
        parameter: MixParameter,
    },
    /// Instrument channel mix (`Volume` or `Pan`), fanned out to post-fader sends.
    ChannelMix {
        channel: ChannelId,
        parameter: MixParameter,
    },
    /// Track send level (`TrackId` -> `BusId`).
    TrackSend {
        track: TrackId,
        target: BusId,
        parameter: SendParameter,
    },
    /// Return bus mix (`Volume` or `Pan`).
    ReturnMix { bus: BusId, parameter: MixParameter },
    /// Master bus output volume (`LinearGain`).
    MasterVolume { bus: BusId },
    /// Instrument output trim (`LinearGain`).
    InstanceTrim { instrument: InstrumentId },
    /// Patch output trim (`LinearGain`).
    PatchTrim { patch: PatchId },
}

impl LiveParameterTarget {
    /// Whether this is a fader or a send, whose slot could hold more than they go to.
    pub(super) const fn stops_at_unity(&self) -> bool {
        matches!(
            self,
            Self::TrackMix {
                parameter: MixParameter::Volume,
                ..
            } | Self::ChannelMix {
                parameter: MixParameter::Volume,
                ..
            } | Self::ReturnMix {
                parameter: MixParameter::Volume,
                ..
            } | Self::TrackSend { .. }
        )
    }

    /// A field of a module.
    #[must_use]
    pub fn node_field(node: NodeId, path: &str) -> Self {
        Self::NodeField {
            node,
            path: path.to_owned(),
        }
    }
}
