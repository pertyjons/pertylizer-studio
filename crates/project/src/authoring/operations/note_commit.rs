//! Recorder projection into ordinary authored notes. No capture/session identity
//! or custody state is persisted, inferred or minted by this primitive.
use super::*;
use crate::notes::{ClipTick, Note, NoteVelocity};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("note commit selection must have an exclusive end after its start")]
pub struct NoteCommitWindowError;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteCommitWindow {
    start: ClipTick,
    end: ClipTick,
}
impl NoteCommitWindow {
    pub fn new(start: ClipTick, end: ClipTick) -> Result<Self, NoteCommitWindowError> {
        if start >= end {
            return Err(NoteCommitWindowError);
        }
        Ok(Self { start, end })
    }
    pub const fn start(self) -> ClipTick {
        self.start
    }
    pub const fn end(self) -> ClipTick {
        self.end
    }
    fn contains(self, tick: ClipTick) -> bool {
        tick >= self.start && tick < self.end
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteCommitMode {
    Overdub,
    Replace,
}
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedNoteDraft {
    pub start: ClipTick,
    pub duration: TickSpan,
    pub pitch: perty_core::midi::MidiNote,
    pub velocity: NoteVelocity,
}
/// Replace removes only existing onsets in the half-open selection, retaining
/// crossing notes whose onset precedes it and notes exactly at its end. Inserted
/// onsets must lie in the selection; durations may extend beyond it. New notes
/// explicitly have no per-note graph, glide, expression, ornament or legato.
/// Every insertion receives a fresh ID, even if it reproduces a removed note.
/// Replacement of a note created earlier in this transaction refuses explicitly;
/// ordinary edits cannot allocate and discard a fresh identity in one compound.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteCommit {
    pub pattern: PatternId,
    pub window: NoteCommitWindow,
    pub mode: NoteCommitMode,
    pub notes: Vec<RecordedNoteDraft>,
}
pub(super) fn apply(
    candidate: &mut ProjectCandidate,
    base: &ProjectDocument,
    batch: &mut AllocationBatch,
    commit: NoteCommit,
    created: &mut Vec<EntityIdentity>,
    touched: &mut BTreeSet<EditedEntity>,
) -> Result<(), EditError> {
    let original = base
        .data()
        .patterns
        .iter()
        .find(|p| p.id == commit.pattern)
        .ok_or(EditError::Missing(EntityIdentity::of(commit.pattern)))?;
    if commit
        .notes
        .iter()
        .any(|n| !commit.window.contains(n.start))
    {
        return Err(EditError::Invalid(
            "recorded note onset lies outside the explicit commit selection",
        ));
    }
    let pattern = candidate
        .patterns
        .iter_mut()
        .find(|p| p.id == commit.pattern)
        .ok_or(EditError::Missing(EntityIdentity::of(commit.pattern)))?;
    if commit.mode == NoteCommitMode::Replace {
        let removed: BTreeSet<_> = pattern
            .notes
            .iter()
            .filter(|n| commit.window.contains(n.start))
            .map(|n| n.id)
            .collect();
        if removed
            .iter()
            .any(|id| !original.notes.iter().any(|n| n.id == *id))
        {
            return Err(EditError::Invalid(
                "recorded replacement cannot remove a staged note creation",
            ));
        }
        pattern.notes.retain(|n| !removed.contains(&n.id));
        pattern.note_order.retain(|id| !removed.contains(id));
        touched.extend(removed.into_iter().map(EditedEntity::Note));
    }
    for draft in commit.notes {
        let id = batch.allocate()?;
        pattern.notes.push(Note {
            id,
            start: draft.start,
            duration: Some(draft.duration),
            pitch: draft.pitch,
            velocity: draft.velocity,
            legato: false,
            glide: None,
            expression: None,
            ornament: None,
            note_graph: None,
        });
        pattern.note_order.push(id);
        created.push(EntityIdentity::of(id));
        touched.insert(EditedEntity::Note(id));
    }
    touched.insert(EditedEntity::Pattern(pattern.id));
    Ok(())
}
