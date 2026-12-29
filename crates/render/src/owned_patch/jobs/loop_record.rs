//! Concurrent multi-source live loop recording, source fences, live take preview,
//! and canonical [`OwnedLoopNoteProjection`] construction for [`super::pattern_loop::PatternLoopPlayback`].
//!
//! Satisfies Tracker T5 prerequisites (`TAKE-INV-001..005`):
//! - Explicit arm intent (`LoopNoteArmContext`), unsnapped raw capture, bounded capacity
//!   with reserved release slots, and rejection of unknown initial key/pedal state.
//! - Multiple concurrent input sources with session-monotonic source generations and
//!   explicit per-source fences (`fence_source`).
//! - Capture-before-monitoring isolation: a monitoring voice or key-range refusal never
//!   erases captured input, and fencing/auto-sealing releases active monitor voices cleanly.
//! - Exact pass boundaries derived from [`LoopClock`]: events at exact wrap belong to the
//!   new pass, releases at exact wrap or in the final half-tick rounding to wrap close the
//!   prior pass cleanly without a phantom carry-in, and held keys continue across wraps with
//!   stable [`RecordedOccurrence`] identity.
//! - Physical key duration stays separate from sustain pedal observations; unclosed keys at
//!   disarm, fence, stop, or panic emit explicit [`LoopSegmentEnding::SyntheticClosure`].
mod event;
mod fence;
mod input;
mod projection;
mod take;
pub use event::{
    CaptureEventDisposition, CaptureSourceEvent, CaptureSourceInitialState, CapturedInputOutcome,
    RecordingSourceId,
};
use fence::BoundSource;
use input::{RawCapturedEvent, RawEventKind};
pub use take::{LiveHeldNote, LiveTakePreview, LoopRecordSealReason, SealedLoopTake};

use super::{
    pattern_loop::{LoopClock, LoopPassIndex, MonitorDispatchOutcome},
    preparation,
};
use perty_core::MidiNote;
use perty_engine::time::{FrameCount, SampleTime};
use perty_project::{
    authoring::{
        jobs::JobError,
        recording::{
            LoopNoteArmContext, LoopSegmentEnding, NativeFrameError, OwnedLoopNoteProjection,
            ProjectedLoopSegment, RecordedOccurrence, RecordedOccurrenceOrdinal, RecordedPassId,
            RecordedSourceGeneration, RecordingLimits, RecordingQuantization,
        },
    },
    automation::SongTick,
    notes::NoteVelocity,
};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

/// Configuration for arming a multi-pass live loop recording on [`super::pattern_loop::PatternLoopPlayback`].
#[derive(Debug, Clone)]
#[must_use]
pub struct LoopRecordConfig {
    pub arm: LoopNoteArmContext,
    pub limits: RecordingLimits,
    /// Maximum accepted age behind the active frontier (audible frontier once device
    /// consumption is reported, otherwise producer frontier) for concurrent delayed inputs.
    pub lateness_allowance: FrameCount,
    /// When `true`, valid key onsets/releases also audition through the player's monitor lane.
    pub monitor_input: bool,
    /// Optional count-in frames before pass 1 begins capturing (monitored if enabled, not recorded).
    pub count_in_frames: FrameCount,
}

/// Active loop recording state owned by [`super::pattern_loop::PatternLoopPlayback`].
pub(crate) struct ActiveLoopRecorder {
    config: LoopRecordConfig,
    /// Continuous stream frame when recording actually opens (after count-in).
    capture_origin: FrameCount,
    /// First loop pass index belonging to pass 1 of this take once count-in finishes.
    base_loop_pass: Option<LoopPassIndex>,
    /// Number of passes observed so far (`1..=max_passes` once capture opens).
    captured_pass_count: usize,
    next_event_serial: u64,
    sources: BTreeMap<RecordingSourceId, BoundSource>,
    events: Vec<RawCapturedEvent>,
    /// Hard ceiling on raw events (`<= projection_notes * 2`); `NoteOn` reserves its own
    /// `NoteOff` slot so capacity exhaustion can never orphan an already-captured note.
    max_raw_events: usize,
    /// Completed segment count plus worst-case remaining-pass segment reservations for every
    /// currently held note, strictly bounded by `projection_notes` so a sealed take can never
    /// fail `SealedLoopTake::project(limits)` due to multi-pass held-note expansion.
    completed_segments: usize,
    reserved_held_segments: usize,
    unsupported_events_refused: u64,
    unmatched_releases: u64,
    /// A pressed pedal was refused, because it came late or the take was full.
    pedal_refused: bool,
    capacity_exhausted: bool,
}

impl ActiveLoopRecorder {
    /// Where capture opens. A count-in is rendered first, so it counts from the producer
    /// frontier. Without one, capture opens at what is heard now: inputs are timed by the
    /// listener, and those that arrive while rendered audio still waits belong to the take.
    fn origin(clock: &LoopClock, count_in: FrameCount) -> Result<FrameCount, JobError> {
        if count_in.as_u64() == 0 {
            return Ok(clock.input_time());
        }
        let end = (clock.rendered_frames().as_u64())
            .checked_add(count_in.as_u64())
            .map(FrameCount::new)
            .ok_or(JobError::Limit("recording capture origin overflow"))?;
        clock.input_time_of(end)
    }

    pub(crate) fn arm(config: LoopRecordConfig, clock: &LoopClock) -> Result<Self, JobError> {
        let _window = config.arm.validate().map_err(preparation)?;
        if config.arm.quantization != RecordingQuantization::Off {
            return Err(preparation(
                "Live loop recording requires unsnapped raw capture (RecordingQuantization::Off)",
            ));
        }
        let expected_start = SongTick::new(
            clock
                .anchor()
                .as_u64()
                .checked_add(clock.window().start().as_u64())
                .ok_or_else(|| preparation("Loop arm anchor + start overflow"))?,
        );
        let expected_end = SongTick::new(
            clock
                .anchor()
                .as_u64()
                .checked_add(clock.window().end().as_u64())
                .ok_or_else(|| preparation("Loop arm anchor + end overflow"))?,
        );
        if config.arm.source.start() != expected_start || config.arm.source.end() != expected_end {
            return Err(preparation(
                "Loop recording source interval does not match active playback loop window",
            ));
        }

        let capture_origin = Self::origin(clock, config.count_in_frames)?;
        let base_loop_pass = if config.count_in_frames.as_u64() == 0 {
            Some(clock.input_pass(capture_origin)?)
        } else {
            None
        };
        let captured_pass_count = usize::from(base_loop_pass.is_some());

        // Strictly honor `projection_notes`: at most 2 raw events (NoteOn + reserved NoteOff)
        // per note, preallocated at arm time so capture never allocates unexpectedly.
        let note_budget = config.limits.projection_notes.get();
        let max_raw_events = note_budget
            .checked_mul(2)
            .ok_or(JobError::Limit("recording event budget overflow"))?;
        let mut events = Vec::new();
        events
            .try_reserve_exact(max_raw_events)
            .map_err(|_| preparation("Failed to preallocate bounded loop recording buffer"))?;

        Ok(Self {
            config,
            capture_origin,
            base_loop_pass,
            captured_pass_count,
            next_event_serial: 1,
            sources: BTreeMap::new(),
            events,
            max_raw_events,
            completed_segments: 0,
            reserved_held_segments: 0,
            unsupported_events_refused: 0,
            unmatched_releases: 0,
            pedal_refused: false,
            capacity_exhausted: false,
        })
    }

    /// The first pass of the take: the one in which capture opens, whatever comes first.
    fn base_pass(&self, clock: &LoopClock) -> Result<LoopPassIndex, JobError> {
        (self.base_loop_pass).map_or_else(|| clock.input_pass(self.capture_origin), Ok)
    }

    pub(crate) const fn capture_origin(&self) -> FrameCount {
        self.capture_origin
    }

    pub(crate) const fn monitor_input(&self) -> bool {
        self.config.monitor_input
    }

    /// Counts every pass as captured when `at` lies after the last one this take may capture.
    pub(crate) fn use_all_passes_before(
        &mut self,
        at: SampleTime,
        clock: &LoopClock,
    ) -> Result<bool, JobError> {
        // A time that cannot be placed is refused as an input, which says why.
        let Ok(mapped) = clock.map_input_timestamp(at) else {
            return Ok(false);
        };
        if at.as_u64() < self.capture_origin.as_u64() {
            return Ok(false);
        }
        let base = self.base_pass(clock)?;
        let max_passes = self.config.arm.max_passes.get();
        let passes = mapped.projected_pass().as_u64().checked_sub(base.as_u64());
        let over = passes
            .and_then(|passes| usize::try_from(passes).ok())
            .is_some_and(|passes| passes >= max_passes);
        if over {
            self.base_loop_pass = Some(base);
            self.captured_pass_count = max_passes;
        }
        Ok(over)
    }

    /// Check render/consumption progress against the active pass limit (`arm.max_passes`).
    ///
    /// When device consumption is active (`consumed_frames > 0`), pass-limit auto-seal follows
    /// the **audible** frontier (`audible_position`) so audible-stamped live inputs and exact
    /// final-wrap releases in the queue-delay tail are never rejected by a premature producer seal.
    /// When no device consumption has been reported (`consumed_frames == 0`), follows the
    /// producer frontier.
    pub(crate) fn observe_progress(&mut self, clock: &LoopClock) -> Result<bool, JobError> {
        if clock.input_time() < self.capture_origin {
            return Ok(false);
        }
        let Some(pos) = clock.input_position()? else {
            return Ok(false);
        };
        let base = match self.base_loop_pass {
            Some(base) => base,
            None => {
                let base = self.base_pass(clock)?;
                self.base_loop_pass = Some(base);
                self.captured_pass_count = 1;
                base
            }
        };
        let elapsed_passes = pos.pass().as_u64().saturating_sub(base.as_u64());
        let max_passes = u64::try_from(self.config.arm.max_passes.get())
            .map_err(|_| JobError::Limit("max passes conversion"))?;
        if elapsed_passes >= max_passes {
            self.captured_pass_count = self.config.arm.max_passes.get();
            return Ok(true);
        }
        let observed = usize::try_from(elapsed_passes.saturating_add(1))
            .unwrap_or(self.config.arm.max_passes.get())
            .min(self.config.arm.max_passes.get());
        if observed > self.captured_pass_count {
            self.captured_pass_count = observed;
        }
        Ok(false)
    }

    fn total_live_held_notes(&self) -> usize {
        self.sources.values().map(|s| s.live_held.len()).sum()
    }
}
