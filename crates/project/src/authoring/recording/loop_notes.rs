//! Joins the chosen passes of a loop take into notes
//! (`TAKE-INV-003`, `TAKE-INV-004`, `TAKE-INV-005`).
use super::types::*;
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
use perty_core::midi::MidiNote;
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
    pub destination: ClipTick,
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
        }
    }

    pub fn validate(&self) -> Result<NoteCommitWindow, RecordingError> {
        commit_window(
            &self.base,
            self.pattern,
            self.source,
            self.destination,
            self.quantization,
        )
    }
}

/// Which passes of a take to put in the project, and how. `base` is the revision that
/// receives the notes. It can be newer than the one the take was recorded on.
#[derive(Debug, Clone)]
#[must_use]
pub struct LoopCommitDraft {
    pub base: ProjectSnapshot,
    pub pattern: PatternId,
    pub source: SourceInterval,
    pub destination: ClipTick,
    pub mode: NoteCommitMode,
    pub quantization: RecordingQuantization,
    pub passes: LoopPassSelection,
    pub carry_out: CarryOutPolicy,
}

impl LoopCommitDraft {
    fn validate_window(&self) -> Result<NoteCommitWindow, RecordingError> {
        commit_window(
            &self.base,
            self.pattern,
            self.source,
            self.destination,
            self.quantization,
        )
    }
}

/// The nearest grid line. A tie goes to the earlier one.
fn quantize(tick: u64, quantization: RecordingQuantization) -> Option<u64> {
    let RecordingQuantization::Grid(grid) = quantization else {
        return Some(tick);
    };
    let grid = grid.as_u64();
    let lower = tick.checked_div(grid)? * grid;
    if tick - lower <= grid / 2 {
        Some(lower)
    } else {
        lower.checked_add(grid)
    }
}
