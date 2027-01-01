//! Full identity for compiler-created stages; never persisted execution addresses.
use super::ProjectNamespace;
use std::num::NonZeroU64;
use thiserror::Error;

/// The declared kind of a processing stage's canonical owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogicalOwnerKind {
    Graph,
    Patch,
    Instrument,
    Track,
    Channel,
    Bus,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{kind:?} logical owner ordinal must be positive")]
pub struct LogicalOwnerIdentityError {
    pub kind: LogicalOwnerKind,
}

macro_rules! owner {
    ($name:ident, $kind:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[must_use]
        pub struct $name {
            namespace: ProjectNamespace,
            ordinal: NonZeroU64,
        }
        impl $name {
            pub const fn new(
                namespace: ProjectNamespace,
                ordinal: u64,
            ) -> Result<Self, LogicalOwnerIdentityError> {
                match NonZeroU64::new(ordinal) {
                    Some(ordinal) => Ok(Self { namespace, ordinal }),
                    None => Err(LogicalOwnerIdentityError {
                        kind: LogicalOwnerKind::$kind,
                    }),
                }
            }
            pub const fn namespace(self) -> ProjectNamespace {
                self.namespace
            }
            pub const fn ordinal(self) -> u64 {
                self.ordinal.get()
            }
        }
    };
}
owner!(LogicalGraphIdentity, Graph);
owner!(LogicalPatchIdentity, Patch);
owner!(LogicalInstrumentIdentity, Instrument);
owner!(LogicalTrackIdentity, Track);
owner!(LogicalChannelIdentity, Channel);
owner!(LogicalBusIdentity, Bus);

/// Identity roles, independently of the kernel or scope chosen to implement them.
/// Compound sends address their stable target rather than their ordering position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DerivedNodeRole {
    GraphOutput {
        owner: LogicalGraphIdentity,
    },
    PatchOutputTrim {
        owner: LogicalPatchIdentity,
    },
    InstanceTrim {
        owner: LogicalInstrumentIdentity,
    },
    /// The independent per-voice output velocity law owned by this instance.
    InstrumentVelocity {
        owner: LogicalInstrumentIdentity,
    },
    /// What the Stereo Outputs of one voice give together, when there are several.
    InstrumentVoiceSum {
        owner: LogicalInstrumentIdentity,
    },
    /// Derived voice-scope note-expression source owned by this instance (`ADR-0104` Stage 8).
    InstrumentNoteSource {
        owner: LogicalInstrumentIdentity,
        source: crate::controller::NoteSource,
    },
    /// Derived transport signal that the scripts of this instance read.
    InstrumentTransport {
        owner: LogicalInstrumentIdentity,
        source: crate::ir::TransportClockSource,
    },
    /// Derived channel-scope controller source owned by this instance (`ADR-0104` Stage 8).
    InstrumentController {
        owner: LogicalInstrumentIdentity,
        kind: crate::controller::ControllerKind,
    },
    TrackPerformanceMix {
        owner: LogicalTrackIdentity,
    },
    /// The instance trim on the way to the sends of a track that shares its instrument.
    TrackSendTrim {
        owner: LogicalTrackIdentity,
    },
    /// A copy of the instrument's insert on the way to such a track's sends.
    TrackSendInsert {
        owner: LogicalTrackIdentity,
        insert: super::LogicalNodeIdentity,
    },
    TrackSend {
        owner: LogicalTrackIdentity,
        target: LogicalBusIdentity,
    },
    ChannelMix {
        owner: LogicalChannelIdentity,
    },
    ChannelLimiter {
        owner: LogicalChannelIdentity,
    },
    ReturnInputSum {
        owner: LogicalBusIdentity,
    },
    ReturnMix {
        owner: LogicalBusIdentity,
    },
    ReturnLimiter {
        owner: LogicalBusIdentity,
    },
    ReturnSend {
        owner: LogicalBusIdentity,
        target: LogicalBusIdentity,
    },
    MasterInputSum {
        owner: LogicalBusIdentity,
    },
    MasterFader {
        owner: LogicalBusIdentity,
    },
    MasterLimiter {
        owner: LogicalBusIdentity,
    },
    MasterMonitor {
        owner: LogicalBusIdentity,
    },
    /// The observation point of one Mod Grid output, for each track the grid runs on.
    ModGridSignal {
        owner: super::LogicalNodeIdentity,
        output: crate::ir::PortId,
        track: Option<LogicalTrackIdentity>,
    },
    /// The amount of one row of a Mod Matrix.
    ModulationRow {
        owner: super::LogicalNodeIdentity,
        row: u16,
    },
    /// One free-running or synced LFO of a Mod Grid, for each track the grid runs on.
    ModGridLfo {
        owner: super::LogicalNodeIdentity,
        track: Option<LogicalTrackIdentity>,
    },
}
impl DerivedNodeRole {
    pub const fn namespace(self) -> ProjectNamespace {
        match self {
            Self::GraphOutput { owner } => owner.namespace(),
            Self::PatchOutputTrim { owner } => owner.namespace(),
            Self::InstanceTrim { owner }
            | Self::InstrumentVelocity { owner }
            | Self::InstrumentVoiceSum { owner }
            | Self::InstrumentNoteSource { owner, .. }
            | Self::InstrumentTransport { owner, .. }
            | Self::InstrumentController { owner, .. } => owner.namespace(),
            Self::TrackPerformanceMix { owner }
            | Self::TrackSendTrim { owner }
            | Self::TrackSendInsert { owner, .. }
            | Self::TrackSend { owner, .. } => owner.namespace(),
            Self::ModGridSignal { owner, .. }
            | Self::ModGridLfo { owner, .. }
            | Self::ModulationRow { owner, .. } => owner.namespace(),
            Self::ChannelMix { owner } | Self::ChannelLimiter { owner } => owner.namespace(),
            Self::ReturnInputSum { owner }
            | Self::ReturnMix { owner }
            | Self::ReturnLimiter { owner }
            | Self::ReturnSend { owner, .. }
            | Self::MasterInputSum { owner }
            | Self::MasterFader { owner }
            | Self::MasterLimiter { owner }
            | Self::MasterMonitor { owner } => owner.namespace(),
        }
    }
}

/// Checked identity distinct from every authored Node, slot, seed and runtime voice.
/// The caller validates owner existence and permitted master/return role in Project.
///
/// ```compile_fail
/// use perty_engine::logical::{DerivedNodeRole, LogicalNodeIdentity, ProjectNamespace};
/// let node = LogicalNodeIdentity::new(ProjectNamespace::from_bytes([0; 16]), 1).unwrap();
/// let role = DerivedNodeRole::GraphOutput { owner: node };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct DerivedNodeIdentity(DerivedNodeRole);
impl DerivedNodeIdentity {
    pub fn new(role: DerivedNodeRole) -> Result<Self, DerivedIdentityError> {
        let target = match role {
            DerivedNodeRole::TrackSend { target, .. }
            | DerivedNodeRole::ReturnSend { target, .. } => Some(target.namespace()),
            _ => None,
        };
        if target.is_some_and(|namespace| namespace != role.namespace()) {
            return Err(DerivedIdentityError::CrossNamespaceSend);
        }
        if let DerivedNodeRole::ModGridSignal {
            owner,
            track: Some(track),
            ..
        }
        | DerivedNodeRole::ModGridLfo {
            owner,
            track: Some(track),
        } = role
            && track.namespace() != owner.namespace()
        {
            return Err(DerivedIdentityError::CrossNamespaceTrack);
        }
        Ok(Self(role))
    }
    pub const fn role(self) -> DerivedNodeRole {
        self.0
    }
    pub const fn namespace(self) -> ProjectNamespace {
        self.0.namespace()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum DerivedIdentityError {
    #[error("derived send owner and target must belong to the same project namespace")]
    CrossNamespaceSend,
    #[error("a Mod Grid node and its track must belong to the same project namespace")]
    CrossNamespaceTrack,
}
