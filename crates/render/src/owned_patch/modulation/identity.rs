//! Stable identities of lowered modulations.
use super::*;

/// Stable authored target identity for a lowered project Mod Grid route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub enum ModGridTargetIdentity {
    Node(perty_project::identity::NodeId),
    TrackMix(perty_project::identity::TrackId),
    ChannelMix(perty_project::identity::ChannelId),
    TrackSend {
        track: perty_project::identity::TrackId,
        target: perty_project::identity::BusId,
    },
    BusMix(perty_project::identity::BusId),
    InstanceTrim(perty_project::identity::InstrumentId),
    PatchTrim(perty_project::identity::PatchId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub enum NativeModulationIdentity {
    /// Route lowered from a patch-local modulation matrix node.
    Matrix {
        owner: LogicalNodeIdentity,
        position: ModMatrixPosition,
    },
    /// Route lowered from a project-level Mod Grid edge and concrete target.
    ModGrid {
        grid: perty_project::identity::GraphId,
        edge: perty_project::identity::EdgeId,
        assignment: Option<perty_project::identity::TrackId>,
        target: ModGridTargetIdentity,
        parameter: ParameterId,
    },
}

impl NativeModulationIdentity {
    pub const fn new(owner: LogicalNodeIdentity, position: ModMatrixPosition) -> Self {
        Self::Matrix { owner, position }
    }
    pub const fn mod_grid(
        grid: perty_project::identity::GraphId,
        edge: perty_project::identity::EdgeId,
        assignment: Option<perty_project::identity::TrackId>,
        target: ModGridTargetIdentity,
        parameter: ParameterId,
    ) -> Self {
        Self::ModGrid {
            grid,
            edge,
            assignment,
            target,
            parameter,
        }
    }
    pub const fn matrix_owner(self) -> Option<LogicalNodeIdentity> {
        match self {
            Self::Matrix { owner, .. } => Some(owner),
            Self::ModGrid { .. } => None,
        }
    }
    pub const fn matrix_position(self) -> Option<ModMatrixPosition> {
        match self {
            Self::Matrix { position, .. } => Some(position),
            Self::ModGrid { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LoweredModulation {
    pub(super) identity: NativeModulationIdentity,
    pub(super) ir: IrModulation,
}

impl LoweredModulation {
    pub(in super::super) const fn new(
        identity: NativeModulationIdentity,
        ir: IrModulation,
    ) -> Self {
        Self { identity, ir }
    }
    pub const fn identity(self) -> NativeModulationIdentity {
        self.identity
    }
    pub const fn ir(self) -> IrModulation {
        self.ir
    }
}
