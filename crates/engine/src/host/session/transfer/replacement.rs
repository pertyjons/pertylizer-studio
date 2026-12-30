//! Compiled-plan readmission with bounded owning retirement.
//!
//! A session has at most one unresolved candidate, including a caller-held unpublished
//! value. Dropping an unresolved value never returns its credit. No queue type enters core.

mod hot;
mod observation;
pub use observation::{
    ObservationAdmission, ObservationAttachmentError, ObservationAttachmentRefusal,
    ObservationReplacementOutcome,
};
mod running;
pub use running::{RunningBoundary, RunningReplacementRequest};

use super::{SessionAudio, SessionControl, SessionSnapshot};
use crate::host::{ConnectionGeneration, HostError};
use crate::identity::TableId;
use crate::plan::PlanId;
use crate::time::StreamEpoch;
use thiserror::Error;

/// A publication occurrence; cloning a compiled plan does not clone this identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PlanPublicationId {
    generation: ConnectionGeneration,
    serial: u64,
}

/// Installation refuses atomically and returns its prepared resources for collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PlanReplacementRefusal {
    #[error("replacement belongs to another connection or device epoch")]
    Origin,
    #[error("ordinary commands changed since replacement preparation")]
    CommandsChanged,
    #[error("replacement requires the unchanged playing position")]
    PositionChanged,
    #[error("outgoing stream still owns note obligations")]
    NoteObligations,
    #[error("outgoing renderer still has output carry")]
    Carry,
    #[error("audio session is closed or faulted")]
    Unavailable,
    #[error("replacement custody or its preparation certificate is inconsistent")]
    NotFresh,
    #[error("running replacement boundary {at} has passed at {clock}")]
    LateRunningBoundary {
        at: crate::time::SampleTime,
        clock: crate::time::SampleTime,
    },
}

/// Owning packet misuse and off-thread preparation errors.
#[derive(Debug, Error)]
pub enum PlanReplacementError {
    #[error("outgoing control still owns note obligations")]
    NoteObligations,
    #[error("plan publication identities are exhausted")]
    IdentityExhausted,
    #[error("replacement changes device geometry")]
    Geometry,
    #[error("replacement preparation failed: {0}")]
    Prepare(#[from] HostError),
    #[error(
        "running replacement requires acknowledged playing transport without commands or replacements"
    )]
    RunningTransport,
    #[error("a representable running replacement boundary could not be chosen")]
    RunningBoundary,
    #[error("running replacement timeline exceeds the cold preparation limit {limit:?}")]
    RunningTimeline {
        limit: crate::quantities::EventCount,
    },
    #[error("running replacement scratch exceeds its metadata allowance")]
    RunningBytes,
    #[error("an LFO to carry over is not a global LFO of its plan, or is listed twice")]
    Lfo,
    #[error("running replacement scratch allocation failed")]
    RunningAllocation,
    #[error("replacement has no matching connection credit")]
    Credit,
    #[error("replacement was already attempted or has not completed")]
    State,
}

/// A scalar receipt survives off-thread destruction of all retired resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PlanReplacementReceipt {
    pub id: PlanPublicationId,
    pub plan: PlanId,
    pub outcome: PlanReplacementOutcome,
    pub retired_compiled_notes: crate::quantities::HeldNoteCount,
    pub observation: ObservationReplacementOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanReplacementOutcome {
    Installed(SessionSnapshot),
    /// The fresh owner was installed, but its transition failed and is terminal.
    Interrupted(SessionSnapshot),
    Refused(PlanReplacementRefusal),
    Cancelled,
}

/// Prepared off-thread. On installation `audio` receives the outgoing audio owner;
/// its accompanying old controller stays on the control thread until collection.
/// The host must retain this box on every failed send and through backend join.
#[must_use]
pub struct PreparedPlanReplacement {
    id: PlanPublicationId,
    epoch: StreamEpoch,
    plan: PlanId,
    prepared_from_table: TableId,
    old_plan: PlanId,
    observation: Option<ObservationAdmission>,
    observation_outcome: ObservationReplacementOutcome,
    command_watermark: u64,
    control: SessionControl,
    audio: SessionAudio,
    outcome: Option<PlanReplacementOutcome>,
    outgoing_table: Option<TableId>,
    retired_compiled_notes: crate::quantities::HeldNoteCount,
    running: running::RunningReset,
}

impl std::fmt::Debug for PreparedPlanReplacement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedPlanReplacement")
            .field("id", &self.id)
            .field("plan", &self.plan)
            .field("outcome", &self.outcome)
            .finish_non_exhaustive()
    }
}

impl PreparedPlanReplacement {
    const fn receipt(&self, outcome: PlanReplacementOutcome) -> PlanReplacementReceipt {
        PlanReplacementReceipt {
            id: self.id,
            plan: self.plan,
            outcome,
            retired_compiled_notes: self.retired_compiled_notes,
            observation: self.observation_outcome,
        }
    }
    pub const fn id(&self) -> PlanPublicationId {
        self.id
    }
    pub const fn plan_id(&self) -> PlanId {
        self.plan
    }
    pub const fn outcome(&self) -> Option<PlanReplacementOutcome> {
        self.outcome
    }
    /// Resolve a parameter slot on this candidate's compiled plan before installation.
    pub fn resolve_parameter(
        &self,
        node: crate::ir::NodeId,
        parameter: crate::ir::ParameterId,
    ) -> Option<crate::plan::ParameterSlot> {
        self.control.plan().resolve_parameter(node, parameter)
    }
    /// Prepare a fresh successor's coalescing live-parameter lane off-thread before
    /// handing the replacement candidate to audio.
    pub fn prepare_parameters(
        &mut self,
        slots: &[crate::plan::ParameterSlot],
        ceiling: crate::quantities::PreparedBytes,
    ) -> Result<(), crate::host::live::LiveInputError> {
        if self.outcome.is_some()
            || self.running.stage != running::RunningStage::Ready
            || self.audio.runtime.closed
            || self.audio.fault.is_some()
        {
            return Err(crate::host::live::LiveInputError::Configuration);
        }
        self.audio
            .runtime
            .parameters
            .prepare(self.audio.renderer.plan(), slots, ceiling)
    }
    /// Seed an active live override onto a fresh, playing running-reset successor
    /// before installation so live previews take effect on quantum 1 (during the fade).
    pub fn seed_parameter(
        &mut self,
        slot: crate::plan::ParameterSlot,
        version: crate::host::live::UpdateVersion,
        value: crate::quantities::ParameterValue,
    ) -> Result<Option<crate::host::live::UpdateVersion>, crate::host::live::LiveInputError> {
        let reset = &self.running;
        if self.outcome.is_some()
            || reset.stage != running::RunningStage::Ready
            || self.audio.runtime.closed
            || self.audio.fault.is_some()
        {
            return Err(crate::host::live::LiveInputError::Configuration);
        }
        if slot.plan() != self.audio.origin.plan {
            return Err(crate::host::live::LiveInputError::Identity);
        }
        let share = usize::try_from(self.audio.runtime.session_share.get())
            .map_err(|_| crate::host::live::LiveInputError::Capacity)?;
        self.audio.runtime.parameters.seed_into_initial(
            slot,
            version,
            value,
            share,
            reset.anchor.time(),
            &mut self.audio.runtime.scheduler,
        )
    }
    /// Atomically seed a multi-slot logical parameter onto a fresh, playing running-reset
    /// successor before installation. Fails without mutating any slot if the group cannot
    /// be admitted in full for quantum 1.
    pub fn seed_parameters(
        &mut self,
        slots: &[crate::plan::ParameterSlot],
        version: crate::host::live::UpdateVersion,
        value: crate::quantities::ParameterValue,
    ) -> Result<(), crate::host::live::LiveInputError> {
        let reset = &self.running;
        if self.outcome.is_some()
            || reset.stage != running::RunningStage::Ready
            || self.audio.runtime.closed
            || self.audio.fault.is_some()
        {
            return Err(crate::host::live::LiveInputError::Configuration);
        }
        if slots
            .iter()
            .any(|slot| slot.plan() != self.audio.origin.plan)
        {
            return Err(crate::host::live::LiveInputError::Identity);
        }
        let share = usize::try_from(self.audio.runtime.session_share.get())
            .map_err(|_| crate::host::live::LiveInputError::Capacity)?;
        self.audio.runtime.parameters.seed_group_into_initial(
            slots,
            version,
            value,
            share,
            reset.anchor.time(),
            &mut self.audio.runtime.scheduler,
        )
    }
}

impl SessionControl {
    pub fn has_replacements(&self) -> bool {
        self.replacement.is_some()
    }

    fn replacement_credit(
        &self,
        candidate: &PreparedPlanReplacement,
    ) -> Result<(), PlanReplacementError> {
        if candidate.id.generation != self.origin.generation || candidate.epoch != self.origin.epoch
        {
            return Err(PlanReplacementError::Credit);
        }
        if self.replacement != Some(candidate.id) {
            return Err(PlanReplacementError::Credit);
        }
        Ok(())
    }

    /// Cancel a value that never reached installation, including a superseded
    /// mailbox cell or a value recovered after backend join. Off-thread only.
    pub fn cancel_replacement(
        &mut self,
        candidate: Box<PreparedPlanReplacement>,
    ) -> Result<PlanReplacementReceipt, (Box<PreparedPlanReplacement>, PlanReplacementError)> {
        if let Err(error) = self.replacement_credit(&candidate) {
            return Err((candidate, error));
        }
        if candidate.outcome.is_some() || candidate.running.stage != running::RunningStage::Ready {
            return Err((candidate, PlanReplacementError::State));
        }
        self.replacement = None;
        Ok(candidate.receipt(PlanReplacementOutcome::Cancelled))
    }

    /// Promote the installed owner's fresh generation. Old audio, control and packet are
    /// destroyed only here.
    pub fn collect_replacement(
        &mut self,
        mut candidate: Box<PreparedPlanReplacement>,
    ) -> Result<PlanReplacementReceipt, (Box<PreparedPlanReplacement>, PlanReplacementError)> {
        if let Err(error) = self.replacement_credit(&candidate) {
            return Err((candidate, error));
        }
        let Some(outcome) = candidate.outcome else {
            return Err((candidate, PlanReplacementError::State));
        };
        self.replacement = None;
        let (PlanReplacementOutcome::Installed(snapshot)
        | PlanReplacementOutcome::Interrupted(snapshot)) = outcome
        else {
            return Ok(candidate.receipt(outcome));
        };
        candidate.control.acknowledged = snapshot;
        candidate.control.closed |=
            self.closed || matches!(outcome, PlanReplacementOutcome::Interrupted(_));
        std::mem::swap(self, &mut candidate.control);
        Ok(candidate.receipt(outcome))
    }
}
