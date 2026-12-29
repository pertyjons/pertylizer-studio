//! Maps output frames to musical positions across passes, seeks and stops.
mod input;
mod segments;
use super::*;
use input::apply_frame_offset_opt;
use segments::{ClockSegment, ClockSegmentKind};

/// Single authoritative project-tempo loop clock and input timestamp mapper.
///
/// Separates continuous stream frames (`rendered_frames`), device-consumed frames
/// (`consumed_frames`), and loop transport segments (playing, seeked, or stopped), and owns
/// one explicit calibrated latency offset (`FrameDelta`) recorded on every mapped input
/// (`TAKE-INV-004`).
#[must_use]
pub struct LoopClock {
    pub(super) tempo: TempoMap,
    pub(super) rate: DeviceSampleRate,
    pub(super) anchor: SongTick,
    pub(super) window: PatternLoopWindow,
    pub(super) base_frame: FrameCount,
    pub(super) loop_frames: FrameCount,
    pub(super) table: ProjectionTable,
    pub(super) rendered_frames: FrameCount,
    pub(super) consumed_frames: FrameCount,
    pub(super) calibrated_offset: FrameDelta,
    pub(super) segments: Vec<ClockSegment>,
}

impl LoopClock {
    /// Prepare a certified project-tempo loop clock over `[anchor + window.start, anchor + window.end]`.
    pub fn prepare(
        snapshot: &ProjectSnapshot,
        rate: DeviceSampleRate,
        anchor: SongTick,
        window: PatternLoopWindow,
    ) -> Result<Self, JobError> {
        let (_, host, limits) = offline_export::audition_settings(rate)?;
        let tempo = sources::tempo(snapshot, host, limits.clock).map_err(preparation)?;
        Self::from_tempo_map(tempo, rate, anchor, window)
    }

    /// Prepare a certified loop clock from an explicit [`TempoMap`].
    /// Refuses if `tempo.sample_rate()` does not match `rate`.
    pub fn from_tempo_map(
        tempo: TempoMap,
        rate: DeviceSampleRate,
        anchor: SongTick,
        window: PatternLoopWindow,
    ) -> Result<Self, JobError> {
        let expected_rate = SampleRate::new(rate.as_f32()).map_err(preparation)?;
        if tempo.sample_rate() != expected_rate {
            return Err(preparation(
                "TempoMap sample rate does not match DeviceSampleRate",
            ));
        }
        let start_tick = anchor
            .as_u64()
            .checked_add(window.start().as_u64())
            .map(MusicalTick::new)
            .ok_or_else(|| preparation("Loop anchor + start overflows"))?;
        let end_tick = anchor
            .as_u64()
            .checked_add(window.end().as_u64())
            .map(MusicalTick::new)
            .ok_or_else(|| preparation("Loop anchor + end overflows"))?;
        let base_pos = tempo.position_of(start_tick).map_err(preparation)?;
        let end_pos = tempo.position_of(end_tick).map_err(preparation)?;
        let loop_len = end_pos
            .as_u64()
            .checked_sub(base_pos.as_u64())
            .filter(|&frames| frames > 0)
            .ok_or_else(|| preparation("Loop window resolves to zero audio frames"))?;
        let table = ProjectionTable::prepare_bounded(
            &tempo,
            start_tick,
            end_tick,
            MAX_PROJECTION_TICKS,
            PROJECTION_TABLE_BYTES,
        )
        .map_err(preparation)?;
        Ok(Self {
            tempo,
            rate,
            anchor,
            window,
            base_frame: FrameCount::new(base_pos.as_u64()),
            loop_frames: FrameCount::new(loop_len),
            table,
            rendered_frames: FrameCount::ZERO,
            consumed_frames: FrameCount::ZERO,
            calibrated_offset: FrameDelta::ZERO,
            segments: vec![ClockSegment {
                rendered_origin: FrameCount::ZERO,
                kind: ClockSegmentKind::Playing {
                    loop_start_frame: FrameCount::ZERO,
                    pass_base: LoopPassIndex::ZERO,
                },
            }],
        })
    }

    pub const fn tempo(&self) -> &TempoMap {
        &self.tempo
    }

    pub const fn rate(&self) -> DeviceSampleRate {
        self.rate
    }

    pub const fn anchor(&self) -> SongTick {
        self.anchor
    }

    pub const fn window(&self) -> PatternLoopWindow {
        self.window
    }

    pub const fn loop_frames(&self) -> FrameCount {
        self.loop_frames
    }

    /// Total continuous audio stream frames rendered since session start (tracks stream clock
    /// continuously, including across stop/panic/resume).
    pub const fn rendered_frames(&self) -> FrameCount {
        self.rendered_frames
    }

    pub const fn consumed_frames(&self) -> FrameCount {
        self.consumed_frames
    }

    /// Number of rendered frames currently buffered ahead of confirmed device consumption.
    pub const fn queue_delay_frames(&self) -> FrameCount {
        FrameCount::new(
            self.rendered_frames
                .as_u64()
                .saturating_sub(self.consumed_frames.as_u64()),
        )
    }

    pub const fn calibrated_offset(&self) -> FrameDelta {
        self.calibrated_offset
    }

    /// Advance confirmed audio-device consumption. Must be monotonic and cannot exceed
    /// `rendered_frames()`.
    pub fn record_consumed_frames(&mut self, consumed: FrameCount) -> Result<(), JobError> {
        if consumed < self.consumed_frames {
            return Err(rendering("Consumed audio frames cannot retreat"));
        }
        if consumed > self.rendered_frames {
            return Err(rendering(
                "Consumed audio frames cannot exceed rendered frames",
            ));
        }
        self.consumed_frames = consumed;
        self.prune_segments();
        Ok(())
    }

    /// Forward-law conversion from pattern-local `ClipTick` to exact frame offset within
    /// `[0, loop_frames]`. Refuses out-of-window ticks without clamping (`TAKE-INV-004`).
    pub fn tick_to_frame(&self, tick: ClipTick) -> Result<FrameCount, JobError> {
        if tick < self.window.start() || tick > self.window.end() {
            return Err(preparation("Tick lies outside pattern loop window"));
        }
        let song_tick = self
            .anchor
            .as_u64()
            .checked_add(tick.as_u64())
            .map(MusicalTick::new)
            .ok_or_else(|| preparation("Musical tick overflow"))?;
        let pos = self.tempo.position_of(song_tick).map_err(preparation)?;
        let offset = pos
            .as_u64()
            .checked_sub(self.base_frame.as_u64())
            .ok_or_else(|| preparation("Tick resolved before loop base frame"))?;
        if offset > self.loop_frames.as_u64() {
            return Err(preparation("Tick resolved beyond certified loop end frame"));
        }
        Ok(FrameCount::new(offset))
    }

    /// Producer render position (ahead of audible playback by `queue_delay_frames()`).
    pub fn producer_position(&self) -> Result<LoopPosition, JobError> {
        self.position_at_engine_frame(self.rendered_frames)
    }

    /// The timestamp of an input that arrives now: the frames the device has consumed, or
    /// those rendered before it reports any. The calibrated offset is not in it.
    /// [`Self::map_input_timestamp`] applies that once, to every input alike.
    pub const fn input_time(&self) -> FrameCount {
        if self.consumed_frames.as_u64() > 0 {
            self.consumed_frames
        } else {
            self.rendered_frames
        }
    }

    /// Where an input that arrives now lands, with the calibrated offset. `None` while a
    /// negative offset puts it before the first frame.
    pub(crate) fn input_position(&self) -> Result<Option<LoopPosition>, JobError> {
        apply_frame_offset_opt(self.input_time(), self.calibrated_offset)?
            .map(|frame| self.position_at_engine_frame(frame))
            .transpose()
    }

    /// The pass that is heard at the input time `at`, or the earliest pass still known when
    /// that lies before the first frame or before the retained history.
    pub(crate) fn input_pass(&self, at: FrameCount) -> Result<LoopPassIndex, JobError> {
        let first = (self.segments.first()).map_or(FrameCount::ZERO, |s| s.rendered_origin);
        let heard = apply_frame_offset_opt(at, self.calibrated_offset)?.unwrap_or(first);
        Ok(self.position_at_engine_frame(heard.max(first))?.pass())
    }

    /// The input time at which the stream frame `frame` is heard. The first frame when a
    /// positive offset puts it before that.
    pub(crate) fn input_time_of(&self, frame: FrameCount) -> Result<FrameCount, JobError> {
        let offset = self.calibrated_offset.as_i64();
        if offset >= 0 {
            return Ok(FrameCount::new(
                frame.as_u64().saturating_sub(offset.unsigned_abs()),
            ));
        }
        (frame.as_u64())
            .checked_add(offset.unsigned_abs())
            .map(FrameCount::new)
            .ok_or(JobError::Limit("input time overflow"))
    }

    /// Audible engine time derived from confirmed consumed frames plus calibrated offset.
    /// Returns `Ok(None)` only during pre-roll when a negative offset precedes stream frame 0.
    pub fn audible_engine_time(&self) -> Result<Option<SampleTime>, JobError> {
        Ok(
            apply_frame_offset_opt(self.consumed_frames, self.calibrated_offset)?
                .map(|frame| SampleTime::new(frame.as_u64())),
        )
    }

    /// Audible playhead derived strictly from confirmed consumed frames (never UI wall clock
    /// or producer render position). Returns `Ok(None)` only during pre-roll before frame 0.
    pub fn audible_position(&self) -> Result<Option<LoopPosition>, JobError> {
        let Some(frame) = apply_frame_offset_opt(self.consumed_frames, self.calibrated_offset)?
        else {
            return Ok(None);
        };
        self.position_at_engine_frame(frame).map(Some)
    }
}
