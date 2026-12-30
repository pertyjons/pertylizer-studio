//! Records and locates stretches of continuous playback.
use super::*;

#[derive(Debug, Clone, Copy)]
pub(super) enum ClockSegmentKind {
    Playing {
        loop_start_frame: FrameCount,
        pass_base: LoopPassIndex,
    },
    Stopped {
        held_pass: LoopPassIndex,
        held_frame_in_pass: FrameCount,
    },
}

#[derive(Debug, Clone, Copy)]
pub(in super::super) struct ClockSegment {
    pub(super) rendered_origin: FrameCount,
    pub(super) kind: ClockSegmentKind,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct LocatedFrame {
    pub(super) pass: LoopPassIndex,
    pub(super) frame_in_pass: FrameCount,
    pub(super) playing: bool,
}

impl LoopClock {
    /// Whether what is heard follows the latest seek, stop, resume or change of tempo.
    /// Until then a timestamp from before it is lost once the device passes it.
    pub fn hears_latest_segment(&self) -> bool {
        self.segments.len() == 1
    }

    pub(in super::super) fn advance_rendered(
        &mut self,
        frames: FrameCount,
    ) -> Result<(), JobError> {
        self.rendered_frames = FrameCount::new(
            self.rendered_frames
                .as_u64()
                .checked_add(frames.as_u64())
                .ok_or(JobError::Limit("rendered frame counter overflow"))?,
        );
        Ok(())
    }

    pub(in super::super) fn record_seek(
        &mut self,
        target_frame: FrameCount,
        playing: bool,
    ) -> Result<(), JobError> {
        let current = self.locate_frame(self.rendered_frames)?;
        let wrapped_target = FrameCount::new(target_frame.as_u64() % self.loop_frames.as_u64());
        let kind = if playing {
            ClockSegmentKind::Playing {
                loop_start_frame: wrapped_target,
                pass_base: current.pass,
            }
        } else {
            ClockSegmentKind::Stopped {
                held_pass: current.pass,
                held_frame_in_pass: wrapped_target,
            }
        };
        self.push_segment(ClockSegment {
            rendered_origin: self.rendered_frames,
            kind,
        });
        Ok(())
    }

    pub(in super::super) fn record_stop(&mut self) -> Result<(), JobError> {
        let current = self.locate_frame(self.rendered_frames)?;
        if !current.playing {
            return Ok(());
        }
        self.push_segment(ClockSegment {
            rendered_origin: self.rendered_frames,
            kind: ClockSegmentKind::Stopped {
                held_pass: current.pass,
                held_frame_in_pass: current.frame_in_pass,
            },
        });
        Ok(())
    }

    pub(in super::super) fn record_resume(&mut self) -> Result<(), JobError> {
        let current = self.locate_frame(self.rendered_frames)?;
        if current.playing {
            return Ok(());
        }
        self.push_segment(ClockSegment {
            rendered_origin: self.rendered_frames,
            kind: ClockSegmentKind::Playing {
                loop_start_frame: current.frame_in_pass,
                pass_base: current.pass,
            },
        });
        Ok(())
    }

    fn push_segment(&mut self, segment: ClockSegment) {
        if let Some(last) = self.segments.last_mut()
            && last.rendered_origin == segment.rendered_origin
        {
            *last = segment;
        } else {
            self.segments.push(segment);
        }
        self.prune_segments();
    }

    pub(super) fn prune_segments(&mut self) {
        let Ok(Some(audible_floor)) =
            apply_frame_offset_opt(self.consumed_frames, self.calibrated_offset)
        else {
            return;
        };
        if let Some(keep_idx) = self
            .segments
            .iter()
            .rposition(|seg| seg.rendered_origin <= audible_floor)
            && keep_idx > 0
        {
            self.segments.drain(0..keep_idx);
        }
    }

    pub(super) fn locate_frame(&self, engine_frame: FrameCount) -> Result<LocatedFrame, JobError> {
        let Some(seg) = self
            .segments
            .iter()
            .rev()
            .find(|seg| seg.rendered_origin <= engine_frame)
            .copied()
        else {
            return Err(rendering(
                "Timestamp precedes retained loop clock segment history",
            ));
        };
        match seg.kind {
            ClockSegmentKind::Stopped {
                held_pass,
                held_frame_in_pass,
            } => Ok(LocatedFrame {
                pass: held_pass,
                frame_in_pass: held_frame_in_pass,
                playing: false,
            }),
            ClockSegmentKind::Playing {
                loop_start_frame,
                pass_base,
            } => {
                let loop_len = self.loop_frames.as_u64();
                let elapsed = engine_frame
                    .as_u64()
                    .checked_sub(seg.rendered_origin.as_u64())
                    .and_then(|d| d.checked_add(loop_start_frame.as_u64()))
                    .ok_or_else(|| rendering("Loop clock frame arithmetic overflow"))?;
                let pass = pass_base
                    .as_u64()
                    .checked_add(elapsed / loop_len)
                    .map(LoopPassIndex::new)
                    .ok_or(JobError::Limit("loop pass index overflow"))?;
                let frame_in_pass = FrameCount::new(elapsed % loop_len);
                Ok(LocatedFrame {
                    pass,
                    frame_in_pass,
                    playing: true,
                })
            }
        }
    }

    /// Compute the floor musical tick in `[window.start, window.end)` for `frame_in_pass < loop_frames`.
    /// Because `frame_in_pass < loop_frames` and `position_of(window.end) == base_frame + loop_frames`,
    /// the floor tick is strictly `< window.end`, monotonically nondecreasing, and valid for `seek`.
    fn floor_tick_in_window(&self, frame_in_pass: FrameCount) -> Result<ClipTick, JobError> {
        let plan_pos = PlanPosition::new(
            self.base_frame
                .as_u64()
                .checked_add(frame_in_pass.as_u64())
                .ok_or_else(|| rendering("Plan position overflow"))?,
        );
        let proj = self.table.lookup(plan_pos).map_err(rendering)?;
        let mut tick = proj
            .tick()
            .as_u64()
            .checked_sub(self.anchor.as_u64())
            .ok_or_else(|| rendering("Projected tick precedes loop anchor"))?;
        // If nearest tick rounded ahead of `frame_in_pass` (including to `window.end`),
        // step back one tick to obtain the exact floor tick within `[window.start, window.end)`.
        if (proj.error().as_i64() > 0 || tick >= self.window.end().as_u64())
            && tick > self.window.start().as_u64()
        {
            tick -= 1;
        }
        Ok(ClipTick::new(tick))
    }

    pub(super) fn position_at_engine_frame(
        &self,
        engine_frame: FrameCount,
    ) -> Result<LoopPosition, JobError> {
        let located = self.locate_frame(engine_frame)?;
        let tick = self.floor_tick_in_window(located.frame_in_pass)?;
        Ok(LoopPosition {
            pass: located.pass,
            frame_in_pass: located.frame_in_pass,
            tick,
        })
    }
}
