//! Cold live-parameter control lane. Neither the device callback nor the engine takes this lock.
mod classify;
mod lane;
mod messages;
mod nodes;
mod values;
pub(super) use classify::classify;
#[cfg(test)]
use lane::lane_error;
pub(super) use lane::{Lane, Publication, PublicationId, applied, confirm_arrangement};
pub(super) use messages::{format_applied, format_rejection};
use nodes::{collect_effect_edits, collect_node_edits, push_if_changed, pv};
use perty_engine::host::live::UpdateVersion;
use perty_project::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    document::Track,
    graph::{GraphNode, NodeDefinition},
    identity::InstrumentId,
    timeline::MixParameter,
};
use perty_render::owned_patch::jobs::{
    ArrangementPlayback, Dial, LiveParameterTarget, ParameterValue, SendParameter, live_parameters,
};
use perty_render::owned_patch::jobs::{JobError, JobStage};
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use values::field_value;
pub(super) use values::read_target_value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Preview,
    Restored,
    Committed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Instrument(InstrumentId),
    Arrangement,
}

#[derive(Clone, Debug)]
pub(super) struct Edit {
    pub phase: Phase,
    pub revision: ProjectRevision,
    pub target: LiveParameterTarget,
    pub value: ParameterValue,
}

impl Edit {
    pub fn dial(&self) -> Dial {
        match self.phase {
            Phase::Preview | Phase::Committed => Dial::Held,
            Phase::Restored => Dial::LetGo,
        }
    }
}

#[cfg(test)]
mod tests;
