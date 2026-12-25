//! Loop passes, positions and the looped window.
use super::*;

/// Zero-based count of completed loop wraps since playback start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct LoopPassIndex(u64);

impl LoopPassIndex {
    pub const ZERO: Self = Self(0);

    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn as_u64(self) -> u64 {
        self.0
    }

    pub fn next(self) -> Result<Self, JobError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(JobError::Limit("loop pass index overflow"))
    }
}

/// Count of loop wrap boundaries crossed during a render call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[must_use]
pub struct LoopWrapCount(u64);

impl LoopWrapCount {
    pub const ZERO: Self = Self(0);

    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn as_u64(self) -> u64 {
        self.0
    }

    pub fn checked_add(self, rhs: Self) -> Result<Self, JobError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(JobError::Limit("loop wrap count overflow"))
    }
}

/// Validated half-open musical loop window `[start, end)` relative to pattern origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PatternLoopWindow {
    pub(super) start: ClipTick,
    pub(super) end: ClipTick,
}

impl PatternLoopWindow {
    pub fn new(start: ClipTick, end: ClipTick) -> Result<Self, JobError> {
        if start >= end {
            return Err(preparation(
                "Pattern loop window must have end strictly greater than start",
            ));
        }
        Ok(Self { start, end })
    }

    pub const fn full_pattern(length: ClipLength) -> Self {
        Self {
            start: ClipTick::new(0),
            end: ClipTick::new(length.as_u64()),
        }
    }

    pub const fn start(self) -> ClipTick {
        self.start
    }

    pub const fn end(self) -> ClipTick {
        self.end
    }

    pub const fn length(self) -> TickSpan {
        TickSpan::new(self.end.as_u64() - self.start.as_u64())
    }
}

/// Exact loop position derived from consumed or rendered audio frames.
/// Private fields enforce that `tick` always lies strictly within `[window.start, window.end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LoopPosition {
    pub(super) pass: LoopPassIndex,
    pub(super) frame_in_pass: FrameCount,
    pub(super) tick: ClipTick,
}

impl LoopPosition {
    pub const fn pass(self) -> LoopPassIndex {
        self.pass
    }

    pub const fn frame_in_pass(self) -> FrameCount {
        self.frame_in_pass
    }

    pub const fn tick(self) -> ClipTick {
        self.tick
    }
}

/// Exact musical mapping of a captured engine-time input event under [`LoopClock`].
///
/// Private fields enforce the half-open window invariant:
/// - `(capture_pass, frame_in_pass)` identifies the captured pass and frame within the
///   current continuous (non-seeked) playback segment.
/// - `(projected_pass, tick)` identifies the nearest certified tick strictly inside
///   `[window.start, window.end)` (when a frame in the final half-tick of `capture_pass`
///   rounds to `window.end`, `projected_pass = capture_pass + 1` and `tick = window.start`).
/// - `frame_error` is the exact signed distance from the captured frame to
///   `(projected_pass, tick)`'s forward frame (`TAKE-INV-004`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct MappedInputPosition {
    pub(super) capture_pass: LoopPassIndex,
    pub(super) frame_in_pass: FrameCount,
    pub(super) projected_pass: LoopPassIndex,
    pub(super) tick: ClipTick,
    pub(super) frame_error: FrameDelta,
    pub(super) applied_offset: FrameDelta,
}

impl MappedInputPosition {
    pub const fn capture_pass(self) -> LoopPassIndex {
        self.capture_pass
    }

    pub const fn frame_in_pass(self) -> FrameCount {
        self.frame_in_pass
    }

    pub const fn projected_pass(self) -> LoopPassIndex {
        self.projected_pass
    }

    pub const fn tick(self) -> ClipTick {
        self.tick
    }

    pub const fn frame_error(self) -> FrameDelta {
        self.frame_error
    }

    pub const fn applied_offset(self) -> FrameDelta {
        self.applied_offset
    }
}

/// Explicit render-deadline status for an onset injected or updated mid-pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum RenderDeadlineCheck {
    /// Onset lies at or after the current producer position and is scheduled in `pass`.
    ReachableInCurrentPass {
        pass: LoopPassIndex,
        onset_frame: FrameCount,
        margin_frames: FrameCount,
    },
    /// Note was already sounding through the temporary take overlay being replaced and was
    /// seamlessly adopted by the committed revision without re-triggering or dropping.
    AdoptedFromOverlay {
        pass: LoopPassIndex,
        onset_frame: FrameCount,
    },
    /// Onset precedes the current producer position (already rendered for `missed_pass`);
    /// retained and scheduled for `next_pass`.
    MissedCurrentPass {
        missed_pass: LoopPassIndex,
        next_pass: LoopPassIndex,
        onset_frame: FrameCount,
        producer_frame: FrameCount,
        late_by_frames: FrameCount,
    },
}
