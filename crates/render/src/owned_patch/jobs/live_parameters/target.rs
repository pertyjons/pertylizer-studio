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
    /// The multimode Filter cutoff requires frequency and Nyquist checks.
    FilterCutoff(NodeId),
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
    /// Convenience constructor for an authored Filter cutoff target.
    #[must_use]
    pub fn filter_cutoff(node: NodeId) -> Self {
        Self::FilterCutoff(node)
    }

    /// Build a typed address from a field on the actual module.
    #[must_use]
    pub fn node_field(node: &GraphNode, path: &str) -> Self {
        if matches!(node.definition, NodeDefinition::Filter(_)) && path == "/cutoff" {
            Self::filter_cutoff(node.id)
        } else {
            Self::NodeField {
                node: node.id,
                path: path.to_owned(),
            }
        }
    }

    #[must_use]
    pub fn cutoff_node(&self) -> Option<NodeId> {
        match self {
            Self::FilterCutoff(node) => Some(*node),
            _ => None,
        }
    }
}
