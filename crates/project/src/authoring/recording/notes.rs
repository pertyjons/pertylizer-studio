//! Note-specific mapping and preparation laws, separate from shared custody.
use super::{backend::*, context::RecordingContext, types::*};
use crate::{
    authoring::{
        operations::{AtomicEdit, NoteCommit, ProjectOperation, RecordedNoteDraft},
        revision::ProjectSnapshot,
    },
    notes::{ClipTick, TickSpan},
};

impl super::context::sealed::Context for ArmContext {}
impl RecordingContext for ArmContext {
    type Draft = CommitDraft;
    type Projection = OwnedNoteProjection;
    fn base(&self) -> &ProjectSnapshot {
        &self.base
    }
    fn draft_base(draft: &CommitDraft) -> &ProjectSnapshot {
        &draft.base
    }
    fn arm_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        note_context_pin(self)
    }
    fn first_draft_retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        note_context_pin(self)
    }
    fn draft_retained_bytes(draft: &CommitDraft) -> Result<RecordingBytes, RecordingError> {
        let CommitDraft {
            base,
            pattern: _,
            source: _,
            destination: _,
            mode: _,
            quantization: _,
            acknowledge_original_tempo: _,
            recovery: _,
        } = draft;
        note_pin_bytes(base)
    }
    fn projection_retained_bytes(
        projection: &OwnedNoteProjection,
    ) -> Result<RecordingBytes, RecordingError> {
        projection
            .notes
            .capacity()
            .checked_mul(size_of::<ProjectedRecordedNote>())
            .and_then(|n| u64::try_from(n).ok())
            .map(RecordingBytes::new)
            .ok_or(RecordingError::Capacity("note projection byte arithmetic"))
    }
    fn acknowledges_original_tempo(draft: &CommitDraft) -> bool {
        draft.acknowledge_original_tempo
    }
    fn validate_arm(&self) -> Result<(), RecordingError> {
        self.validate().map(|_| ())
    }
    fn validate_draft(&self, draft: &CommitDraft, first: bool) -> Result<(), RecordingError> {
        if draft.source != self.source
            || draft.mode != self.mode
            || draft.quantization != self.quantization
        {
            return Err(RecordingError::Intent(
                "retry cannot change armed source interval, mode or quantization",
            ));
        }
        if first && *draft != self.first_draft() {
            return Err(RecordingError::Intent(
                "first attempt must exactly match its armed intent and base",
            ));
        }
        let _window = draft.validate_window()?;
        Ok(())
    }
    fn validate_recovery(draft: &CommitDraft) -> Result<(), RecordingError> {
        if draft.recovery.is_some() {
            return Err(RecordingError::Intent(
                "explicit incomplete recovery projection is not implemented",
            ));
        }
        Ok(())
    }
    fn prepare_edit(
        &self,
        draft: &CommitDraft,
        projection: &OwnedNoteProjection,
        limits: RecordingLimits,
    ) -> Result<AtomicEdit, RecordingError> {
        let bytes = projection
            .notes
            .capacity()
            .checked_mul(size_of::<ProjectedRecordedNote>())
            .and_then(|n| {
                n.checked_add(
                    projection
                        .notes
                        .len()
                        .checked_mul(size_of::<RecordedNoteDraft>())?,
                )
            })
            .and_then(|n| u64::try_from(n).ok());
        if projection.notes.len() > limits.projection_notes.get()
            || bytes.is_none_or(|n| n > limits.projection_bytes.as_u64())
        {
            return Err(RecordingError::Capacity("owned projection and note drafts"));
        }
        let mut notes = Vec::new();
        notes
            .try_reserve_exact(projection.notes.len())
            .map_err(|_| RecordingError::Capacity("note draft allocation"))?;
        let granted = projection
            .notes
            .capacity()
            .checked_mul(size_of::<ProjectedRecordedNote>())
            .and_then(|n| {
                n.checked_add(
                    notes
                        .capacity()
                        .checked_mul(size_of::<RecordedNoteDraft>())?,
                )
            })
            .and_then(|n| u64::try_from(n).ok());
        if granted.is_none_or(|n| n > limits.projection_bytes.as_u64()) {
            return Err(RecordingError::Capacity(
                "granted owned projection and note drafts",
            ));
        }
        for (index, note) in projection.notes.iter().enumerate() {
            if projection.notes[..index]
                .iter()
                .any(|earlier| earlier.occurrence == note.occurrence)
            {
                return Err(RecordingError::Projection {
                    occurrence: note.occurrence,
                    reason: "duplicate performed occurrence",
                });
            }
            if note.start < draft.source.start()
                || note.start >= draft.source.end()
                || note.end <= note.start
            {
                return Err(RecordingError::Projection {
                    occurrence: note.occurrence,
                    reason: "projected note is outside the selected source or has no duration",
                });
            }
            let snapped = quantize(note.start.as_u64(), draft.quantization).map_err(|_| {
                RecordingError::Projection {
                    occurrence: note.occurrence,
                    reason: "quantized onset overflows",
                }
            })?;
            if snapped < draft.source.start().as_u64() || snapped >= draft.source.end().as_u64() {
                return Err(RecordingError::Projection {
                    occurrence: note.occurrence,
                    reason: "quantized onset is outside the selected source interval",
                });
            }
            let relative = snapped - draft.source.start().as_u64();
            let local = draft
                .destination
                .origin
                .as_u64()
                .checked_add(relative)
                .ok_or(RecordingError::Projection {
                    occurrence: note.occurrence,
                    reason: "mapped onset overflows",
                })?;
            notes.push(RecordedNoteDraft {
                start: ClipTick::new(local),
                duration: TickSpan::new(note.end.as_u64() - note.start.as_u64()),
                pitch: note.pitch,
                velocity: note.velocity,
            });
        }
        let window = draft.validate_window()?;

        Ok(AtomicEdit::single(ProjectOperation::CommitNotes(
            NoteCommit {
                pattern: draft.pattern,
                window,
                mode: draft.mode,
                notes,
            },
        )))
    }
    fn check_preparation(
        snapshot: &ProjectSnapshot,
        edit: &AtomicEdit,
        _projection: &OwnedNoteProjection,
        limits: RecordingLimits,
    ) -> Result<(), RecordingError> {
        check_note_preparation(snapshot, edit, limits)
    }
}

fn note_context_pin(context: &ArmContext) -> Result<RecordingBytes, RecordingError> {
    // Exhaustive patterns force a retention decision when a field is added.
    let ArmContext {
        base,
        pattern: _,
        source: _,
        destination: _,
        mode: _,
        quantization: _,
    } = context;
    note_pin_bytes(base)
}
pub(super) fn note_pin_bytes(snapshot: &ProjectSnapshot) -> Result<RecordingBytes, RecordingError> {
    retained_pin_bytes(snapshot)
        .map(RecordingBytes::new)
        .ok_or(RecordingError::Capacity("note snapshot pin arithmetic"))
}

impl CommitDraft {
    fn validate_window(
        &self,
    ) -> Result<crate::authoring::operations::NoteCommitWindow, RecordingError> {
        validate_mapping(
            &self.base,
            self.pattern,
            self.source,
            self.destination,
            self.quantization,
        )
    }
}

pub(super) fn quantize(
    tick: u64,
    quantization: RecordingQuantization,
) -> Result<u64, RecordingError> {
    let RecordingQuantization::Grid(grid) = quantization else {
        return Ok(tick);
    };
    let grid = grid.as_u64();
    if grid == 0 {
        return Err(RecordingError::Intent("quantization grid must be positive"));
    }
    let lower = tick / grid * grid;
    if tick - lower <= grid / 2 {
        Ok(lower)
    } else {
        lower
            .checked_add(grid)
            .ok_or(RecordingError::Intent("quantized onset overflows"))
    }
}

/// Admit the logical encoded candidate and result budgets before the ordinary
/// application preparation allocates them. Only CommitNotes enters this seam.
/// The bound uses the actual maximum-width serialized Note shape, not a guessed
/// per-note constant; replacement can only reduce the encoded document size.
pub(super) fn check_note_preparation(
    snapshot: &crate::authoring::revision::ProjectSnapshot,
    edit: &AtomicEdit,
    limits: RecordingLimits,
) -> Result<(), RecordingError> {
    let [ProjectOperation::CommitNotes(commit)] = edit.operations() else {
        return Err(RecordingError::Intent(
            "recording preparation requires one note commit",
        ));
    };
    let existing = snapshot
        .document()
        .data()
        .patterns
        .iter()
        .find(|p| p.id == commit.pattern)
        .map_or(0, |p| p.notes.len());
    let bound = note_preparation_bound(snapshot, &commit.notes, existing);
    let Some((preparation, receipt)) = bound else {
        return Err(RecordingError::Capacity("note preparation arithmetic"));
    };
    if preparation > limits.preparation_bytes.as_u64() || receipt > limits.receipt_bytes.as_u64() {
        return Err(RecordingError::Capacity(
            "note candidate or receipt entitlement",
        ));
    }
    Ok(())
}

fn note_preparation_bound(
    snapshot: &crate::authoring::revision::ProjectSnapshot,
    notes: &[RecordedNoteDraft],
    existing: usize,
) -> Option<(u64, u64)> {
    use crate::{identity::NoteId, notes::Note};
    struct Count(u64);
    impl std::io::Write for Count {
        fn write(&mut self, value: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(u64::try_from(value.len()).map_err(std::io::Error::other)?)
                .ok_or_else(|| std::io::Error::other("encoded note size overflow"))?;
            Ok(value.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut growth = Count(20); // possible allocation high-water decimal growth
    for draft in notes {
        let note = Note {
            id: NoteId::try_from(u64::MAX).ok()?,
            start: draft.start,
            duration: Some(draft.duration),
            pitch: draft.pitch,
            velocity: draft.velocity,
            legato: false,
            glide: None,
            expression: None,
            ornament: None,
            note_graph: None,
        };
        serde_json::to_writer(&mut growth, &note).ok()?;
        growth.0 = growth.0.checked_add(22)?; // order ID and both array separators
    }
    // Created IDs, affected IDs and history's affected IDs may each grow a Vec
    // to twice the number of entries. A fixed minimum covers result/diagnostics.
    let entities = u64::try_from(existing.checked_add(notes.len())?.checked_add(1)?).ok()?;
    let receipt = entities
        .checked_mul(
            u64::try_from(
                size_of::<crate::identity_table::EntityIdentity>()
                    .checked_add(size_of::<crate::authoring::operations::AffectedReference>())?
                    .checked_mul(2)?,
            )
            .ok()?,
        )?
        .checked_add(2048)?;
    // Include before/after captures and independently charged source asset pins,
    // plus temporary encoded construction and history/result metadata.
    let preparation = pin_bytes(snapshot)?
        .checked_mul(4)?
        .checked_add(growth.0.checked_mul(2)?)?
        .checked_add(receipt.checked_mul(3)?)?;
    Some((preparation, receipt))
}
