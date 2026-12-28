//! Compiled-plan readmission with bounded owning retirement.
//!
//! Five credits bound all prepared candidates, including caller-held unpublished
//! values. Dropping an unresolved value never returns its credit. A host supplies
//! the latest-wins mailbox and an owning return lane; no queue type enters core.

mod continuation;
#[cfg(feature = "mixed-transfer-rehearsal")]
pub(crate) use continuation::same_program as same_continuation_program;
mod hot;
mod observation;
pub use observation::{
    ObservationAdmission, ObservationAttachmentError, ObservationAttachmentRefusal,
    ObservationReplacementOutcome,
};
mod running;
pub use running::{RunningEditMode, RunningExactResetStorageQuote, RunningReplacementRequest};
#[cfg(test)]
mod stopped_observation_tests;
#[cfg(test)]
mod tests;

use super::{SessionAudio, SessionControl, SessionSnapshot, SessionTransferLimits};
use crate::host::{ConnectionGeneration, HostError};
use crate::identity::TableId;
use crate::plan::{CompiledPlan, PlanId};
use crate::profile::HostProfile;
use crate::schedule::AdmittedCompiledStream;
use crate::time::{PlanPosition, StreamAnchor, StreamEpoch};
use thiserror::Error;

/// Maximum unresolved candidates, across every host and callback location.
pub const REPLACEMENT_CREDITS: usize = 5;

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
    #[error("replacement is older than an already attempted publication")]
    Superseded,
    #[error("ordinary commands changed since replacement preparation")]
    CommandsChanged,
    #[error("replacement requires the unchanged stopped position")]
    PositionChanged,
    #[error("outgoing stream still owns note obligations")]
    NoteObligations,
    #[error("outgoing renderer still has output carry")]
    Carry,
    #[error("audio session is closed or faulted")]
    Unavailable,
    #[error("replacement custody or its preparation certificate is inconsistent")]
    NotFresh,
    #[error("voice continuation refused: {0}")]
    Continuation(crate::plan::ContinuationError),
    #[error("running replacement boundary {at} has passed at {clock}")]
    LateRunningBoundary {
        at: crate::time::SampleTime,
        clock: crate::time::SampleTime,
    },
    #[error("replacement was prepared for a different outgoing identity table")]
    MigrationOrigin,
    #[error("compatible migration refused: {0}")]
    Migration(crate::render::GlobalMigrationError),
}

/// Owning packet misuse and off-thread preparation errors.
#[derive(Debug, Error)]
pub enum PlanReplacementError {
    #[error(transparent)]
    Storage(#[from] crate::schedule::ScheduleStorageError),
    #[error(transparent)]
    IdentityStorage(#[from] crate::identity::IdentityStorageError),
    #[error("running reset backing layout is not representable")]
    RunningLayout,
    #[error("replacement requires acknowledged stopped transport with no command credits")]
    Transport,
    #[error("outgoing control still owns note obligations")]
    NoteObligations,
    #[error("all five replacement credits are occupied")]
    Full,
    #[error("plan publication identities are exhausted")]
    IdentityExhausted,
    #[error("replacement changes device geometry")]
    Geometry,
    #[error("replacement preparation failed: {0}")]
    Prepare(#[from] HostError),
    #[error("voice continuation preparation failed: {0}")]
    Continuation(#[from] crate::plan::ContinuationError),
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
    #[error("collect the outgoing plan's earlier retirement first")]
    OutgoingTable,
    #[error("compatible migration preparation failed: {0}")]
    Migration(#[from] crate::render::GlobalMigrationError),
}

impl From<super::SessionPreparationStorageError> for PlanReplacementError {
    fn from(error: super::SessionPreparationStorageError) -> Self {
        use super::SessionPreparationStorageError;
        // Preserve each actual cause without nesting the large SessionError in
        // another wrapper. These causes originate during cold preparation.
        match error {
            SessionPreparationStorageError::Session(error) => HostError::from(error).into(),
            SessionPreparationStorageError::Layout(error) => Self::Storage(error),
            SessionPreparationStorageError::Identity(error) => Self::IdentityStorage(error),
            SessionPreparationStorageError::Renderer(error) => HostError::from(error).into(),
            SessionPreparationStorageError::Publication(error) => HostError::from(error).into(),
        }
    }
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
    expected_position: PlanPosition,
    command_watermark: u64,
    control: SessionControl,
    audio: SessionAudio,
    outcome: Option<PlanReplacementOutcome>,
    outgoing_table: Option<TableId>,
    migration: Option<crate::render::PreparedGlobalMigration>,
    retired_compiled_notes: crate::quantities::HeldNoteCount,
    running: Option<Box<running::RunningReset>>,
    continuation: Option<Box<continuation::ContinuingReplacement>>,
    continuation_unavailable: Option<crate::plan::ContinuationError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum PlanReplacementKind {
    StoppedReset,
    StoppedCompatible,
    RunningReset,
    RunningCompatible,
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
    /// Optional reset witness failure; the ordinary reset itself remains fully prepared.
    pub const fn continuation_unavailable(&self) -> Option<crate::plan::ContinuationError> {
        self.continuation_unavailable
    }
    pub const fn id(&self) -> PlanPublicationId {
        self.id
    }
    pub const fn plan_id(&self) -> PlanId {
        self.plan
    }
    /// Prepared controller's epoch, before this packet is consumed by collection.
    /// A fresh-owner reset installs this exact epoch. This scalar observation is
    /// not an adoption acknowledgement or native-continuation certificate.
    pub const fn prepared_epoch(&self) -> StreamEpoch {
        self.control.origin.epoch
    }
    pub const fn outcome(&self) -> Option<PlanReplacementOutcome> {
        self.outcome
    }
    /// Eligible authored non-voice records, not proof that this candidate was installed.
    pub fn compatible_records(&self) -> crate::quantities::RecordCount {
        self.migration.as_ref().map_or(
            crate::quantities::RecordCount::NONE,
            crate::render::PreparedGlobalMigration::records,
        )
    }
    pub fn migration_bytes(&self) -> crate::quantities::PreparedBytes {
        self.migration.as_ref().map_or(
            crate::quantities::PreparedBytes::NONE,
            crate::render::PreparedGlobalMigration::bytes,
        )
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
            || self.continuation.is_some()
            || self
                .running
                .as_ref()
                .is_some_and(|reset| reset.stage != running::RunningStage::Ready)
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
        let Some(reset) = self.running.as_ref() else {
            return Err(crate::host::live::LiveInputError::Configuration);
        };
        if self.outcome.is_some()
            || self.continuation.is_some()
            || reset.stage != running::RunningStage::Ready
            || !matches!(
                reset.target,
                crate::host::session::PlaybackState::Playing(_)
            )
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
        let Some(reset) = self.running.as_ref() else {
            return Err(crate::host::live::LiveInputError::Configuration);
        };
        if self.outcome.is_some()
            || self.continuation.is_some()
            || reset.stage != running::RunningStage::Ready
            || !matches!(
                reset.target,
                crate::host::session::PlaybackState::Playing(_)
            )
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
        self.replacement_credits.iter().any(Option::is_some)
    }

    /// Compilation precedes this call. Failure never invalidates the previous plan
    /// or a host's previously published valid candidate. At most one synchronous
    /// preparation may borrow this control; the selected credit bounds that transient.
    pub fn prepare_replacement(
        &mut self,
        plan: std::sync::Arc<CompiledPlan>,
        stream: AdmittedCompiledStream,
        profile: HostProfile,
        limits: SessionTransferLimits,
    ) -> Result<Box<PreparedPlanReplacement>, PlanReplacementError> {
        self.prepare_replacement_with_state(
            plan,
            super::SessionTimeline::Keyed(stream),
            profile,
            limits,
            false,
        )
    }

    /// Preserve eligible unchanged authored non-voice DSP state at a stopped boundary. Voice,
    /// identity, script, modulation and compiler-helper migration are not implied.
    /// The existing reset replacement remains available for unsupported graphs.
    pub fn prepare_compatible_replacement(
        &mut self,
        plan: std::sync::Arc<CompiledPlan>,
        stream: AdmittedCompiledStream,
        profile: HostProfile,
        limits: SessionTransferLimits,
    ) -> Result<Box<PreparedPlanReplacement>, PlanReplacementError> {
        self.prepare_replacement_with_state(
            plan,
            super::SessionTimeline::Keyed(stream),
            profile,
            limits,
            true,
        )
    }

    /// Prepare a stopped reset using the original admitted exact references.
    /// The same replacement credits, acknowledgement and cold collection apply.
    pub fn prepare_exact_replacement(
        &mut self,
        plan: std::sync::Arc<CompiledPlan>,
        stream: crate::schedule::exact::AdmittedExactCompiledStream,
        profile: HostProfile,
        limits: SessionTransferLimits,
    ) -> Result<Box<PreparedPlanReplacement>, PlanReplacementError> {
        self.prepare_replacement_with_state(
            plan,
            super::SessionTimeline::Exact(stream),
            profile,
            limits,
            false,
        )
    }

    fn prepare_replacement_with_state(
        &mut self,
        plan: std::sync::Arc<CompiledPlan>,
        stream: super::SessionTimeline,
        profile: HostProfile,
        limits: SessionTransferLimits,
        compatible: bool,
    ) -> Result<Box<PreparedPlanReplacement>, PlanReplacementError> {
        use crate::host::session::PlaybackState;
        let PlaybackState::Stopped(position) = self.acknowledged.playback else {
            return Err(PlanReplacementError::Transport);
        };
        if self.closed || self.held != 0 {
            return Err(PlanReplacementError::Transport);
        }
        if self.control.has_replacement_obligations() {
            return Err(PlanReplacementError::NoteObligations);
        }
        let index = self
            .replacement_credits
            .iter()
            .position(Option::is_none)
            .ok_or(PlanReplacementError::Full)?;
        let serial = self
            .publication_serial
            .checked_add(1)
            .ok_or(PlanReplacementError::IdentityExhausted)?;
        let previous = self.control.plan();
        if plan.sample_rate() != previous.sample_rate()
            || plan.channel_layout() != previous.channel_layout()
            || plan.maximum_block_size() != previous.maximum_block_size()
        {
            return Err(PlanReplacementError::Geometry);
        }
        let (control, audio) = Self::prepare_pair(plan, stream, profile, limits, Some(self))?;
        let migration = if compatible {
            // Bound this call's map allowance; different caller limits do not
            // establish a shared byte ledger for the outstanding boxes.
            let available = limits
                .control_bytes
                .get()
                .checked_sub(control.bytes.get())
                .ok_or(crate::render::GlobalMigrationError::Bytes)?
                / REPLACEMENT_CREDITS as u64;
            Some(crate::render::PreparedGlobalMigration::prepare(
                self.control.plan(),
                control.control.plan(),
                crate::quantities::PreparedBytes::measured(available),
            )?)
        } else {
            None
        };
        let id = PlanPublicationId {
            generation: self.origin.generation,
            serial,
        };
        let candidate = Box::new(PreparedPlanReplacement {
            id,
            epoch: self.origin.epoch,
            plan: control.origin.plan,
            prepared_from_table: self.origin.table,
            old_plan: self.origin.plan,
            observation: None,
            observation_outcome: ObservationReplacementOutcome::NotAttached,
            expected_position: position,
            command_watermark: self.acknowledged_serial,
            control,
            audio,
            outcome: None,
            outgoing_table: None,
            migration,
            retired_compiled_notes: crate::quantities::HeldNoteCount::NONE,
            running: None,
            continuation: None,
            continuation_unavailable: None,
        });
        self.replacement_credits[index] = Some(id);
        self.publication_serial = serial;
        Ok(candidate)
    }

    fn replacement_credit(
        &self,
        candidate: &PreparedPlanReplacement,
    ) -> Result<usize, PlanReplacementError> {
        if candidate.id.generation != self.origin.generation || candidate.epoch != self.origin.epoch
        {
            return Err(PlanReplacementError::Credit);
        }
        self.replacement_credits
            .iter()
            .position(|entry| *entry == Some(candidate.id))
            .ok_or(PlanReplacementError::Credit)
    }

    /// Cancel a value that never reached installation, including a superseded
    /// mailbox cell or a value recovered after backend join. Off-thread only.
    pub fn cancel_replacement(
        &mut self,
        candidate: Box<PreparedPlanReplacement>,
    ) -> Result<PlanReplacementReceipt, (Box<PreparedPlanReplacement>, PlanReplacementError)> {
        let index = match self.replacement_credit(&candidate) {
            Ok(index) => index,
            Err(error) => return Err((candidate, error)),
        };
        if candidate.outcome.is_some()
            || candidate.continuation.as_ref().is_some_and(|continuation| {
                continuation.stage != continuation::ContinuationStage::Ready
            })
            || candidate
                .running
                .as_ref()
                .is_some_and(|reset| reset.stage != running::RunningStage::Ready)
        {
            return Err((candidate, PlanReplacementError::State));
        }
        self.replacement_credits[index] = None;
        Ok(PlanReplacementReceipt {
            id: candidate.id,
            plan: candidate.plan,
            outcome: PlanReplacementOutcome::Cancelled,
            retired_compiled_notes: crate::quantities::HeldNoteCount::NONE,
            observation: candidate.observation_outcome,
        })
    }

    /// Collect in installation order; a mismatched outgoing table returns the box.
    /// Stopped replacement retains ordinary issuers; running reset promotes its fresh
    /// generation, while native continuation rebinds the actual existing authority.
    /// Old audio, control and packet are destroyed only here.
    pub fn collect_replacement(
        &mut self,
        mut candidate: Box<PreparedPlanReplacement>,
    ) -> Result<PlanReplacementReceipt, (Box<PreparedPlanReplacement>, PlanReplacementError)> {
        let index = match self.replacement_credit(&candidate) {
            Ok(index) => index,
            Err(error) => return Err((candidate, error)),
        };
        let Some(outcome) = candidate.outcome else {
            return Err((candidate, PlanReplacementError::State));
        };
        if candidate.continuation.is_some() {
            return self.collect_continuing_replacement(candidate, index, outcome);
        }
        if candidate.running.is_some()
            && matches!(
                outcome,
                PlanReplacementOutcome::Installed(_) | PlanReplacementOutcome::Interrupted(_)
            )
        {
            let snapshot = match outcome {
                PlanReplacementOutcome::Installed(snapshot)
                | PlanReplacementOutcome::Interrupted(snapshot) => snapshot,
                _ => return Err((candidate, PlanReplacementError::State)),
            };
            if candidate.outgoing_table != Some(self.origin.table) {
                return Err((candidate, PlanReplacementError::OutgoingTable));
            }
            if self
                .replacement_credits
                .iter()
                .flatten()
                .any(|id| *id != candidate.id)
            {
                return Err((candidate, PlanReplacementError::State));
            }
            self.replacement_credits[index] = None;
            candidate.control.acknowledged = snapshot;
            candidate.control.closed |=
                self.closed || matches!(outcome, PlanReplacementOutcome::Interrupted(_));
            std::mem::swap(self, &mut candidate.control);
            return Ok(PlanReplacementReceipt {
                id: candidate.id,
                plan: candidate.plan,
                outcome,
                retired_compiled_notes: candidate.retired_compiled_notes,
                observation: candidate.observation_outcome,
            });
        }
        if let PlanReplacementOutcome::Installed(snapshot) = outcome {
            if candidate.outgoing_table != Some(self.origin.table) {
                return Err((candidate, PlanReplacementError::OutgoingTable));
            }
            let crate::host::session::PlaybackState::Stopped(position) = snapshot.playback else {
                return Err((candidate, PlanReplacementError::State));
            };
            candidate.control.acknowledged = snapshot;
            candidate.control.acknowledged_serial = self.acknowledged_serial;
            candidate.control.serial = self.serial;
            candidate.control.last_offer = self.last_offer;
            candidate.control.closed = self.closed;
            candidate.control.publication_serial = self.publication_serial;
            candidate.control.replacement_credits = self.replacement_credits;
            candidate
                .control
                .control
                .synchronize_replacement_anchor(StreamAnchor::new(snapshot.clock, position));
            std::mem::swap(self, &mut candidate.control);
        }
        self.replacement_credits[index] = None;
        Ok(PlanReplacementReceipt {
            id: candidate.id,
            plan: candidate.plan,
            outcome,
            retired_compiled_notes: candidate.retired_compiled_notes,
            observation: candidate.observation_outcome,
        })
    }
}
