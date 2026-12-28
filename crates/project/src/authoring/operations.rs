//! Experimental Application Core: typed, serialized (by `&mut self`) cold edits.
//!
//! Frontends hold snapshots and submit intents, never the privileged revision
//! owner. These Rust payloads are not persisted schemas or frontend wire DTOs.
//! The initial vocabulary is deliberately closed; additions need payload and
//! conformance definitions. Compilation/activation and undo/redo are separate.

mod capture;
pub use capture::{CanonicalCapture, CaptureError};
mod asset_collection;
pub use asset_collection::{
    AssetCollectionEntry, AssetCollectionError, AssetCollectionLimits, AssetCollectionOutcome,
    AssetCollectionPlan, AssetCollectionReport, AssetCollectionStatus,
};
mod audio_import;
mod audit;
pub use audio_import::{
    InsertRecordedSampler, RecordedAudioDraft, RecordedAudioMaterialError, RecordedAudioTrigger,
    RecordedSampleDraft, RecordedSamplerDraft, RecordedSamplerInsertionError,
};
mod editing;
mod grids;
pub use grids::GridEdit;
mod edits;
pub use editing::{EditorEdit, GroupProperty, MusicalEdit, PatternProperties, ScriptValue};
mod factories;
mod fork;
mod locals;
mod note_commit;
pub use locals::{
    GraphTarget, InstrumentGraph, InstrumentTarget, LocalEndpoint, LocalGraphEdit, NodeTarget,
};
pub use note_commit::{
    NoteCommit, NoteCommitMode, NoteCommitWindow, NoteCommitWindowError, RecordedNoteDraft,
};
mod gesture;
mod history;
pub use gesture::{GestureDraft, GestureError, GestureUpdate, GestureUpdateStatus};
mod preparation;
pub use history::{
    HistoryControlError, HistoryDirection, HistoryPosition, HistoryStateId, HistoryTrimReport,
};
mod replacement;
pub use factories::{
    BoundTrackDraft, ChannelDraft, FactoryConnection, FactoryEndpoint, GraphDraft, InstrumentDraft,
    NativeNodeFactory, NodeDraft, NoteDraft, PatchDraft, PatternDraft, PatternTarget,
    SamplerParameters,
};
pub use replacement::SongReset;
mod samples;
pub use edits::{
    AutomationEdit, AutomationLaneDraft, AutomationLaneOwner, ConnectionPreview, DeleteEntity,
    GraphConnection, GraphEdit, InstrumentEdit, InstrumentProperty, NodeSlotDraft, RoutingEdit,
    SlotBinding, TrackEdit,
};
pub use fork::ForkInstrument;
pub use preparation::{OperationReservation, PreparedOperation, ReservedOperation};
pub use samples::{
    OneZoneMapDraft, PcmSampleImport, SampleImportError, SampleImportMetadata, SampleMapTarget,
};

use std::collections::BTreeSet;
use thiserror::Error;

use super::{
    AllocationAuthority, AllocationBatch,
    revision::{
        DocumentRevisionOwner, ExpectedRevision, OpenInstanceId, ProjectRevision, ProjectSnapshot,
        RevisionError, SnapshotEffect,
    },
};
use crate::{
    automation::{SongTick, TargetOwner},
    document::{
        AutomationTrack, InstrumentTrack, ProjectCandidate, ProjectDocument, Track, TrackMetadata,
        TrackPerformanceMix, TrackSendBinding,
    },
    graph::NodeDefinition,
    identity::{
        AllocationError, AutomationLaneId, BusId, ChannelId, ClipId, EdgeId, GraphId, InstrumentId,
        NodeId, NoteId, PatchId, PatternId, PlacementId, TrackId,
    },
    identity_table::{EntityIdentity, IdentityTableError},
    notes::TickSpan,
    timeline::{AutomationPlacement, LoopMode, NodeBinding, PatternPlacement, Placement},
    values::{Frequency, LinearGain, Pan, Transpose},
};

mod apply;
use apply::*;
mod limits;
pub use limits::*;
mod refusals;
use refusals::*;
mod results;
pub use results::*;
mod vocabulary;
pub use vocabulary::*;

/// Owns the sole mutable publication capability. One host owns this facade and
/// serializes calls. Possessing `&mut` is the trusted in-process authority;
/// remote syntax/authentication must be checked before calling it. No mutable
/// owner or arbitrary candidate publication is exposed. History restoration is
/// restricted to retained transactions through the same publication boundary.
#[derive(Debug)]
#[must_use]
pub struct ApplicationCore {
    owner: DocumentRevisionOwner,
    last_operation: OperationOrdinal,
    limits: ApplicationLimits,
    history: Vec<CommittedChange>,
    history_position: HistoryPosition,
    history_base: HistoryStateId,
    preparation_epoch: history::PreparationEpoch,
}
impl ApplicationCore {
    pub fn new(
        owner: DocumentRevisionOwner,
        limits: ApplicationLimits,
    ) -> Result<Self, OperationAdmissionError> {
        if owner.snapshot().encoded_length() > limits.document_bytes.get() {
            return Err(OperationAdmissionError::InitialDocumentLimit);
        }
        if asset_byte_length(owner.admitted_assets())
            .is_none_or(|bytes| bytes.as_u64() > limits.retained_asset_bytes.as_u64())
        {
            return Err(OperationAdmissionError::InitialAssetLimit);
        }
        let mut history = Vec::new();
        history
            .try_reserve_exact(limits.history_units.get())
            .map_err(|_| OperationAdmissionError::HistoryCapacity)?;
        let initial = owner.snapshot();
        if initial.retained_storage_bytes()?.as_u64() > limits.restoration_bytes.as_u64()
            || history::capacity_bytes(&history)
                .is_none_or(|bytes| bytes > limits.history_bytes.as_u64())
        {
            return Err(OperationAdmissionError::InitialHistoryLimit);
        }
        Ok(Self {
            owner,
            last_operation: OperationOrdinal(0),
            limits,
            history,
            history_position: HistoryPosition::ZERO,
            history_base: HistoryStateId::root(initial.revision()),
            preparation_epoch: history::PreparationEpoch::ZERO,
        })
    }
    pub fn snapshot(&self) -> ProjectSnapshot {
        self.owner.snapshot()
    }
    pub fn history(&self) -> &[CommittedChange] {
        &self.history
    }

    pub fn execute(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<OperationResult, OperationAdmissionError> {
        self.execute_with_origin(expected, edit, OperationOrigin::Local)
    }

    pub fn execute_with_origin(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
        origin: OperationOrigin,
    ) -> Result<OperationResult, OperationAdmissionError> {
        let prepared = self.prepare_with_origin(expected, edit, origin)?;
        self.finish_preparation(prepared)
    }

    /// Perform all fallible candidate, result and history preparation without
    /// publishing. The host owns the returned candidate and must bound how many
    /// it retains: logical preparation limits apply per request, not as a queue.
    /// Admission consumes one OperationId even when the candidate is dropped.
    pub fn prepare(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        self.prepare_with_origin(expected, edit, OperationOrigin::Local)
    }

    /// Fix trusted host attribution at admission, including refused/no-op work.
    pub fn prepare_with_origin(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
        origin: OperationOrigin,
    ) -> Result<PreparedOperation, OperationAdmissionError> {
        let (before, mut result) = self.admit_preparation(origin)?;
        let change = match self.prepare_change(expected, edit, before.clone(), &mut result) {
            Ok(change) => change,
            Err(error) => {
                result.diagnostics.push(error);
                None
            }
        };
        Ok(PreparedOperation {
            epoch: self.preparation_epoch,
            before,
            result,
            change,
        })
    }

    fn admit_preparation(
        &mut self,
        origin: OperationOrigin,
    ) -> Result<(ProjectSnapshot, OperationResult), OperationAdmissionError> {
        let ordinal = self
            .last_operation
            .0
            .checked_add(1)
            .ok_or(OperationAdmissionError::CounterExhausted)?;
        self.last_operation = OperationOrdinal(ordinal);
        let before = self.owner.snapshot();
        let id = OperationId {
            instance: before.revision().instance(),
            ordinal: self.last_operation,
        };
        let result = OperationResult {
            id,
            origin,
            base: before.revision(),
            result: before.revision(),
            effect: OperationEffect::None,
            diagnostics: vec![],
            created: vec![],
            affected: vec![],
            compile_impact: CompileImpact::None,
        };
        Ok((before, result))
    }

    fn prepare_change(
        &mut self,
        expected: ExpectedRevision,
        edit: AtomicEdit,
        before: ProjectSnapshot,
        result: &mut OperationResult,
    ) -> Result<Option<preparation::PreparedChange>, OperationDiagnostic> {
        self.owner
            .check_expected(expected)
            .map_err(revision_diagnostic)?;
        if edit.0.len() > self.limits.operations.get() {
            return Err(diagnostic(
                DiagnosticCode::ResourceLimit,
                DiagnosticPath::Candidate,
                "atomic edit exceeds the operation-count limit",
            ));
        }
        let material_bytes = if let [ProjectOperation::InsertRecordedSampler(request)] =
            edit.0.as_slice()
        {
            let required = request.insertion_preparation_bytes().map_err(|error| {
                EditError::RecordedMaterial(error).at(DiagnosticPath::Candidate)
            })?;
            if required.as_u64() > self.limits.preparation_bytes.as_u64() {
                return Err(diagnostic(
                    DiagnosticCode::ResourceLimit,
                    DiagnosticPath::Candidate,
                    "recorded audio input and native material exceed the preparation-byte limit",
                ));
            }
            // incoming_bytes already charges the one PCM payload below. Keep
            // its header and other input/material storage in the extra charge.
            required
                .as_u64()
                .checked_sub(
                    u64::try_from(request.pcm().asset().bytes().len()).map_err(|_| {
                        EditError::Invalid("recorded PCM length overflow")
                            .at(DiagnosticPath::Candidate)
                    })?,
                )
                .ok_or_else(|| {
                    EditError::Invalid("invalid recorded material accounting")
                        .at(DiagnosticPath::Candidate)
                })?
        } else {
            0
        };
        let mut candidate = before.document().candidate();
        let mut state = OperationState::new(self.owner.admitted_assets().clone());
        state.additional_preparation_bytes = material_bytes;
        let sole_operation = edit.0.len() == 1;
        let operations = match edit.0.as_slice() {
            [ProjectOperation::ForkInstrument(request)] => {
                candidate = fork::prepare(&self.owner, &before, request, self.limits, &mut state)?;
                vec![]
            }
            _ => edit.0,
        };
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        for (position, operation) in operations.into_iter().enumerate() {
            let path = DiagnosticPath::Operation(OperationPosition::new(position));
            if position != 0 && matches!(operation, ProjectOperation::ResetSong(_)) {
                return Err(
                    EditError::Invalid("song reset must be the first atomic operation").at(path),
                );
            }
            if !sole_operation && matches!(operation, ProjectOperation::InsertRecordedSampler(_)) {
                return Err(EditError::Invalid(
                    "recorded sampler insertion must be the sole atomic operation",
                )
                .at(path));
            }
            let new_track = apply_operation(
                &mut candidate,
                before.document(),
                &mut batch,
                operation,
                &mut state,
            )
            .map_err(|error| error.at(path))?;
            state.finish_step(new_track);
        }
        candidate.allocation = batch
            .candidate_snapshot(&authority)
            .map_err(|error| EditError::Allocation(error).at(DiagnosticPath::Candidate))?;
        let removed: BTreeSet<_> = state
            .touched
            .iter()
            .filter(|entity| entity.removed(&candidate))
            .filter_map(|entity| entity.entity())
            .chain(edits::removed_slots(before.document().data(), &candidate))
            .collect();
        let prepared = self
            .owner
            .prepare(expected, candidate, state.samples.assets)
            .map_err(|error| deletion_diagnostic(error, &removed))?;
        if prepared.encoded_length() > self.limits.document_bytes.get() {
            return Err(diagnostic(
                DiagnosticCode::ResourceLimit,
                DiagnosticPath::Candidate,
                "candidate exceeds the document-byte limit",
            ));
        }
        let preparation_bytes =
            u64::try_from(before.encoded_length())
                .ok()
                .and_then(|before_bytes| {
                    u64::try_from(prepared.encoded_length())
                        .ok()
                        .and_then(|after_bytes| {
                            before_bytes
                                .checked_add(after_bytes)?
                                .checked_add(state.samples.incoming_bytes)?
                                .checked_add(state.additional_preparation_bytes)
                        })
                });
        if asset_byte_length(prepared.admitted_assets())
            .is_none_or(|bytes| bytes.as_u64() > self.limits.retained_asset_bytes.as_u64())
            || preparation_bytes.is_none_or(|bytes| bytes > self.limits.preparation_bytes.as_u64())
        {
            return Err(diagnostic(
                DiagnosticCode::ResourceLimit,
                DiagnosticPath::Candidate,
                "candidate exceeds the retained-asset or logical preparation-byte limit",
            ));
        }
        let old = before.document().data();
        let new = prepared.candidate().data();
        let observed = audit::detect(
            before.document(),
            prepared.candidate(),
            &state.created,
            &state.touched,
        )?;
        let changes = observed.changes;
        let affected = observed.affected;
        // Check the publication primitive's encoded effect as well as the typed
        // semantic diff. Disagreement is an internal refusal, never a false
        // success or a silently dropped canonical change in release builds.
        match (prepared.effect(), affected.is_empty()) {
            (SnapshotEffect::Unchanged, true) => return Ok(None),
            (SnapshotEffect::Published, false) => {}
            _ => {
                return Err(diagnostic(
                    DiagnosticCode::InternalFailure,
                    DiagnosticPath::Candidate,
                    "encoded and typed operation effects disagree",
                ));
            }
        }
        if self.history_position.get() >= self.limits.history_units.get() {
            return Err(diagnostic(
                DiagnosticCode::ResourceLimit,
                DiagnosticPath::History,
                "retained history is full; no change was published",
            ));
        }
        let mut compile_impact = changes
            .iter()
            .map(|entity| entity.compile_impact(old, new))
            .max()
            .unwrap_or(CompileImpact::None);
        if !state.created.is_empty() {
            compile_impact = CompileImpact::Plan;
        }
        // Finish every history/result allocation and capture the exact future
        // snapshot before a final reservation can authorize publication.
        let after = prepared.publication_snapshot();
        let change = CommittedChange {
            operation: result.id,
            origin: result.origin,
            before,
            after,
            affected: affected.clone(),
            compile_impact,
        };
        self.check_history_storage(&change, history::HistoryMovement::Append)?;
        result.result = change.after.revision();
        result.effect = OperationEffect::Complete;
        result.created = state.created;
        result.affected = affected;
        result.compile_impact = compile_impact;
        Ok(Some(preparation::PreparedChange {
            document: Box::new(prepared),
            history: Box::new(change),
            movement: history::HistoryMovement::Append,
        }))
    }
}

#[cfg(test)]
pub(super) mod tests;

fn asset_byte_length(assets: &crate::assets::CanonicalAssets) -> Option<RetainedAssetByteCount> {
    assets
        .iter()
        .try_fold(0_u64, |total, asset| {
            total.checked_add(asset.payload_bytes().ok()?.as_u64())
        })
        .map(RetainedAssetByteCount::new)
}

#[cfg(test)]
mod origin_tests;
