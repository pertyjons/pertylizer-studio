//! Multi-pass loop note selection, carry-in/carry-out resolution, commit preview,
//! and canonical custody (`TAKE-INV-003`, `TAKE-INV-004`, `TAKE-INV-005`).
use super::{
    context::RecordingContext,
    notes::{check_note_preparation, note_pin_bytes, quantize},
    types::*,
};
use crate::{
    authoring::{
        operations::{
            AtomicEdit, NoteCommit, NoteCommitMode, NoteCommitWindow, ProjectOperation,
            RecordedNoteDraft,
        },
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    identity::{NoteId, PatternId},
    notes::{ClipTick, NoteVelocity, TickSpan},
};
use perty_core::MidiNote;
use std::collections::{BTreeMap, BTreeSet};

mod preview;
pub use preview::*;
mod selection;
pub use selection::*;

/// Immutable arm context for multi-pass loop note recording.
#[derive(Debug, Clone)]
#[must_use]
pub struct LoopNoteArmContext {
    pub base: ProjectSnapshot,
    pub pattern: PatternId,
    pub source: SourceInterval,
    pub destination: NoteDestination,
    pub mode: NoteCommitMode,
    pub quantization: RecordingQuantization,
    pub max_passes: RecordedPassCount,
}

impl LoopNoteArmContext {
    pub fn draft(&self, passes: LoopPassSelection, carry_out: CarryOutPolicy) -> LoopCommitDraft {
        LoopCommitDraft {
            base: self.base.clone(),
            pattern: self.pattern,
            source: self.source,
            destination: self.destination,
            mode: self.mode,
            quantization: self.quantization,
            passes,
            carry_out,
            acknowledge_original_tempo: false,
            recovery: None,
        }
    }

    pub fn validate(&self) -> Result<NoteCommitWindow, RecordingError> {
        validate_mapping(
            &self.base,
            self.pattern,
            self.source,
            self.destination,
            self.quantization,
        )
    }
}

/// Commit/retry draft for multi-pass loop note recording.
/// `source`, `mode`, and `quantization` remain fixed to the armed intent; `passes`,
/// `carry_out`, and `base` (on conflict retry) can be updated across attempts.
#[derive(Debug, Clone)]
#[must_use]
pub struct LoopCommitDraft {
    pub base: ProjectSnapshot,
    pub pattern: PatternId,
    pub source: SourceInterval,
    pub destination: NoteDestination,
    pub mode: NoteCommitMode,
    pub quantization: RecordingQuantization,
    pub passes: LoopPassSelection,
    pub carry_out: CarryOutPolicy,
    pub acknowledge_original_tempo: bool,
    pub recovery: Option<RecoverySelection>,
}

impl PartialEq for LoopCommitDraft {
    fn eq(&self, other: &Self) -> bool {
        self.base.revision() == other.base.revision()
            && self.base.shares_lifetime(&other.base)
            && self.pattern == other.pattern
            && self.source == other.source
            && self.destination == other.destination
            && self.mode == other.mode
            && self.quantization == other.quantization
            && self.passes == other.passes
            && self.carry_out == other.carry_out
            && self.acknowledge_original_tempo == other.acknowledge_original_tempo
            && self.recovery == other.recovery
    }
}

impl LoopCommitDraft {
    fn validate_window(&self) -> Result<NoteCommitWindow, RecordingError> {
        validate_mapping(
            &self.base,
            self.pattern,
            self.source,
            self.destination,
            self.quantization,
        )
    }
}

impl super::context::sealed::Context for LoopNoteArmContext {}

impl RecordingContext for LoopNoteArmContext {
    type Draft = LoopCommitDraft;
    type Projection = OwnedLoopNoteProjection;

    fn base(&self) -> &ProjectSnapshot {
        &self.base
    }

    fn draft_base(draft: &LoopCommitDraft) -> &ProjectSnapshot {
        &draft.base
    }

    fn arm_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        let Self {
            base,
            pattern: _,
            source: _,
            destination: _,
            mode: _,
            quantization: _,
            max_passes: _,
        } = self;
        Ok(note_pin_bytes(base))
    }

    fn first_draft_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        let base_bytes = note_pin_bytes(&self.base).as_u64();
        let selection_bytes = self
            .max_passes
            .get()
            .checked_mul(size_of::<RecordedPassId>())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(RecordingError::Capacity("loop pass selection arithmetic"))?;
        base_bytes
            .checked_add(selection_bytes)
            .map(RecordingBytes::new)
            .ok_or(RecordingError::Capacity("loop draft pin arithmetic"))
    }

    fn draft_retained_bytes(draft: &LoopCommitDraft) -> Result<RecordingBytes, RecordingError> {
        let LoopCommitDraft {
            base,
            pattern: _,
            source: _,
            destination: _,
            mode: _,
            quantization: _,
            passes,
            carry_out: _,
            acknowledge_original_tempo: _,
            recovery: _,
        } = draft;
        let base_bytes = note_pin_bytes(base).as_u64();
        let selection_bytes = passes
            .retained_bytes()
            .ok_or(RecordingError::Capacity("loop pass selection arithmetic"))?;
        base_bytes
            .checked_add(selection_bytes)
            .map(RecordingBytes::new)
            .ok_or(RecordingError::Capacity("loop draft pin arithmetic"))
    }

    fn projection_retained_bytes(
        projection: &OwnedLoopNoteProjection,
    ) -> Result<RecordingBytes, RecordingError> {
        projection_owned_bytes(projection)
            .map(RecordingBytes::new)
            .ok_or(RecordingError::Capacity("loop projection byte arithmetic"))
    }

    fn acknowledges_original_tempo(draft: &LoopCommitDraft) -> bool {
        draft.acknowledge_original_tempo
    }

    fn validate_arm(&self) -> Result<(), RecordingError> {
        self.validate().map(|_| ())
    }

    fn validate_draft(&self, draft: &LoopCommitDraft, first: bool) -> Result<(), RecordingError> {
        if draft.source != self.source
            || draft.mode != self.mode
            || draft.quantization != self.quantization
        {
            return Err(RecordingError::Intent(
                "retry cannot change armed source interval, mode or quantization",
            ));
        }
        if draft.passes.len() > self.max_passes.get() {
            return Err(RecordingError::Capacity(
                "selected pass count exceeds armed pass limit",
            ));
        }
        if first
            && (draft.base.revision() != self.base.revision()
                || !draft.base.shares_lifetime(&self.base)
                || draft.pattern != self.pattern
                || draft.destination != self.destination
                || draft.acknowledge_original_tempo
                || draft.recovery.is_some())
        {
            return Err(RecordingError::Intent(
                "first attempt must match its armed intent and base",
            ));
        }
        let _window = draft.validate_window()?;
        Ok(())
    }

    fn validate_recovery(draft: &LoopCommitDraft) -> Result<(), RecordingError> {
        if draft.recovery.is_some() {
            return Err(RecordingError::Intent(
                "explicit incomplete recovery projection is not implemented",
            ));
        }
        Ok(())
    }

    fn prepare_edit(
        &self,
        draft: &LoopCommitDraft,
        projection: &OwnedLoopNoteProjection,
        limits: RecordingLimits,
    ) -> Result<AtomicEdit, RecordingError> {
        if projection.passes.len() > self.max_passes.get() {
            return Err(RecordingError::Capacity(
                "captured pass count exceeds armed pass limit",
            ));
        }
        let preview = preview_loop_commit(draft, projection, limits)?;
        let mut notes = Vec::new();
        notes
            .try_reserve_exact(preview.inserted_notes.len())
            .map_err(|_| RecordingError::Capacity("note draft allocation"))?;
        for entry in preview.inserted_notes {
            notes.push(entry.draft);
        }
        let granted = projection_owned_bytes(projection).and_then(|n| {
            n.checked_add(
                u64::try_from(
                    notes
                        .capacity()
                        .checked_mul(size_of::<RecordedNoteDraft>())?,
                )
                .ok()?,
            )
        });
        if granted.is_none_or(|n| n > limits.projection_bytes.as_u64()) {
            return Err(RecordingError::Capacity(
                "granted loop projection and note drafts",
            ));
        }
        Ok(AtomicEdit::single(ProjectOperation::CommitNotes(
            NoteCommit {
                pattern: draft.pattern,
                window: preview.window,
                mode: draft.mode,
                notes,
            },
        )))
    }

    fn check_preparation(
        snapshot: &ProjectSnapshot,
        edit: &AtomicEdit,
        _projection: &OwnedLoopNoteProjection,
        limits: RecordingLimits,
    ) -> Result<(), RecordingError> {
        check_note_preparation(snapshot, edit, limits)
    }
}

fn projection_owned_bytes(projection: &OwnedLoopNoteProjection) -> Option<u64> {
    let passes = projection
        .passes
        .capacity()
        .checked_mul(size_of::<RecordedPassId>())?;
    let segments = projection
        .segments
        .capacity()
        .checked_mul(size_of::<ProjectedLoopSegment>())?;
    u64::try_from(passes.checked_add(segments)?).ok()
}
