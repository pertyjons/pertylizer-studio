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

    /// Produce the canonical unsnapped [`OwnedLoopNoteProjection`] under `limits` for
    /// [`perty_project::authoring::recording::preview_loop_commit`],
    /// [`super::super::pattern_loop::PatternLoopPlayback::preview_overdub`], and atomic commit.
    pub fn project(&self, limits: RecordingLimits) -> Result<OwnedLoopNoteProjection, JobError> {
        let count = self.segments.len();
        let pass_count = self.passes.len();
        let bytes = count
            .checked_mul(size_of::<ProjectedLoopSegment>())
            .and_then(|b| b.checked_add(pass_count.checked_mul(size_of::<RecordedPassId>())?))
            .and_then(|b| u64::try_from(b).ok());
        if count > limits.projection_notes.get()
            || bytes.is_none_or(|b| b > limits.projection_bytes.as_u64())
        {
            return Err(preparation("Sealed loop take projection exceeds budget"));
        }
        let mut passes = Vec::new();
        passes
            .try_reserve_exact(pass_count)
            .map_err(|_| preparation("Loop projection pass allocation failed"))?;
        passes.extend_from_slice(&self.passes);

        let mut segments = Vec::new();
        segments
            .try_reserve_exact(count)
            .map_err(|_| preparation("Loop projection segment allocation failed"))?;
        segments.extend_from_slice(&self.segments);

        Ok(OwnedLoopNoteProjection {
            passes,
            segments,
            controllers: self.controllers,
        })
    }
}
