//! Live previews and sealed takes.
use super::*;

/// Reason a loop recording session transitioned into [`SealedLoopTake`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopRecordSealReason {
    /// Caller explicitly disarmed recording while leaving playback running.
    Disarmed,
    /// Sequenced playback was stopped while armed.
    TransportStopped,
    /// Panic was triggered while armed.
    Panic,
    /// Playback's audible frontier reached the end of the final admitted pass (`arm.max_passes`).
    MaxPassesReached,
    /// All bound input sources were explicitly fenced.
    AllSourcesFenced,
}

/// Currently held live note exposed in [`LiveTakePreview`] before key release, fence, or seal.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct LiveHeldNote {
    pub source: RecordingSourceId,
    pub occurrence: RecordedOccurrence,
    pub start_pass: RecordedPassId,
    pub start_tick: SongTick,
    pub pitch: MidiNote,
    pub velocity: NoteVelocity,
}

/// Real-time preview of completed segments and currently held notes in an armed take.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct LiveTakePreview {
    pub passes: Vec<RecordedPassId>,
    pub completed_segments: Vec<ProjectedLoopSegment>,
    pub held_notes: Vec<LiveHeldNote>,
    pub unsupported_events_refused: u64,
    pub capacity_exhausted: bool,
}

/// Immutable sealed multi-pass loop take retained after disarm, stop, panic, fence, or pass limit.
#[derive(Debug, Clone)]
#[must_use]
pub struct SealedLoopTake {
    pub(super) arm: LoopNoteArmContext,
    pub(super) passes: Vec<RecordedPassId>,
    pub(super) segments: Vec<ProjectedLoopSegment>,
    pub(super) unsupported_events_refused: u64,
    pub(super) unmatched_releases: u64,
    pub(super) controllers: bool,
    pub(super) capacity_exhausted: bool,
    pub(super) sealed_by: LoopRecordSealReason,
}

impl SealedLoopTake {
    pub const fn arm(&self) -> &LoopNoteArmContext {
        &self.arm
    }

    pub fn passes(&self) -> &[RecordedPassId] {
        &self.passes
    }

    pub fn segments(&self) -> &[ProjectedLoopSegment] {
        &self.segments
    }

    pub const fn unsupported_events_refused(&self) -> u64 {
        self.unsupported_events_refused
    }

    /// Releases of keys that were neither pressed in the take nor known to be down before it.
    pub const fn unmatched_releases(&self) -> u64 {
        self.unmatched_releases
    }

    pub const fn capacity_exhausted(&self) -> bool {
        self.capacity_exhausted
    }

    pub const fn sealed_by(&self) -> LoopRecordSealReason {
        self.sealed_by
    }

    /// The notes of the take, unsnapped. Capture already reserved room for them.
    pub fn project(
        &self,
        max_notes: RecordedNoteCount,
    ) -> Result<OwnedLoopNoteProjection, JobError> {
        if self.segments.len() > max_notes.get() {
            return Err(preparation("Sealed loop take holds too many notes"));
        }
        Ok(OwnedLoopNoteProjection {
            passes: self.passes.clone(),
            segments: self.segments.clone(),
            controllers: self.controllers,
        })
    }
}
