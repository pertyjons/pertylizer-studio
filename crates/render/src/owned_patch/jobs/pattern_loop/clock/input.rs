//! Maps input timestamps and checks render deadlines.
use super::*;

pub(super) fn apply_frame_offset_opt(
    frame: FrameCount,
    offset: FrameDelta,
) -> Result<Option<FrameCount>, JobError> {
    let raw = offset.as_i64();
    if raw >= 0 {
        frame
            .as_u64()
            .checked_add(raw.unsigned_abs())
            .map(|v| Some(FrameCount::new(v)))
            .ok_or_else(|| rendering("Calibrated frame timestamp overflows"))
    } else {
        Ok(frame
            .as_u64()
            .checked_sub(raw.unsigned_abs())
            .map(FrameCount::new))
    }
}

fn apply_frame_offset_checked(
    frame: FrameCount,
    offset: FrameDelta,
) -> Result<FrameCount, JobError> {
    apply_frame_offset_opt(frame, offset)?
        .ok_or_else(|| rendering("Calibrated input timestamp precedes playback epoch"))
}

impl LoopClock {
    /// Configure the single calibrated frame offset applied to audible time and input mapping.
    /// Refuses if the resulting audible frame would precede retained clock history.
    pub fn set_calibrated_offset(&mut self, offset: FrameDelta) -> Result<(), JobError> {
        // Before the first frame is heard, that frame is the next to be needed.
        let audible =
            apply_frame_offset_opt(self.consumed_frames, offset)?.unwrap_or(FrameCount::ZERO);
        let earliest = self
            .segments
            .first()
            .ok_or_else(|| rendering("Loop clock segment history is empty"))?
            .rendered_origin;
        if audible < earliest {
            return Err(rendering(
                "Calibrated offset moves audible time before retained clock history",
            ));
        }
        self.calibrated_offset = offset;
        Ok(())
    }

    /// Map a captured input timestamp (`engine_time`) to exact pass, frame-in-pass, and
    /// certified `TAKE-INV-004` musical tick strictly inside `[window.start, window.end)`.
    ///
    /// Refuses timestamps that precede retained clock history (e.g., pruned before a seek),
    /// fall during stopped transport, or lie outside the certified projection table.
    pub fn map_input_timestamp(
        &self,
        engine_time: SampleTime,
    ) -> Result<MappedInputPosition, JobError> {
        let adjusted = apply_frame_offset_checked(
            FrameCount::new(engine_time.as_u64()),
            self.calibrated_offset,
        )?;
        let located = self.locate_frame(adjusted)?;
        if !located.playing {
            return Err(rendering(
                "Input timestamp falls during stopped loop transport",
            ));
        }
        let plan_pos = PlanPosition::new(
            self.base_frame
                .as_u64()
                .checked_add(located.frame_in_pass.as_u64())
                .ok_or_else(|| rendering("Plan position overflow"))?,
        );
        let proj = self.table.lookup(plan_pos).map_err(rendering)?;
        let local_tick = proj
            .tick()
            .as_u64()
            .checked_sub(self.anchor.as_u64())
            .ok_or_else(|| rendering("Projected tick precedes loop anchor"))?;
        // A frame in the last half-tick of `capture_pass` whose nearest certified tick is
        // `window.end` maps to `projected_pass = capture_pass + 1` at `window.start`, while
        // `(capture_pass, frame_in_pass)` still identifies the exact captured frame.
        let (projected_pass, tick) = if local_tick == self.window.end().as_u64() {
            (located.pass.next()?, self.window.start())
        } else {
            (located.pass, ClipTick::new(local_tick))
        };
        Ok(MappedInputPosition {
            capture_pass: located.pass,
            frame_in_pass: located.frame_in_pass,
            projected_pass,
            tick,
            frame_error: proj.error(),
            applied_offset: self.calibrated_offset,
        })
    }

    /// Check whether an onset at `onset_tick` can still be scheduled in the currently
    /// rendering pass or has already been passed by the producer render frontier.
    pub fn check_render_deadline(
        &self,
        onset_tick: ClipTick,
    ) -> Result<RenderDeadlineCheck, JobError> {
        if onset_tick < self.window.start() || onset_tick >= self.window.end() {
            return Err(preparation("Onset tick lies outside half-open loop window"));
        }
        let onset_frame = self.tick_to_frame(onset_tick)?;
        self.check_frame_deadline(onset_frame)
    }

    pub(in super::super) fn check_frame_deadline(
        &self,
        onset_frame: FrameCount,
    ) -> Result<RenderDeadlineCheck, JobError> {
        let producer = self.producer_position()?;
        if onset_frame >= producer.frame_in_pass {
            Ok(RenderDeadlineCheck::ReachableInCurrentPass {
                pass: producer.pass,
                onset_frame,
                margin_frames: FrameCount::new(
                    onset_frame.as_u64() - producer.frame_in_pass.as_u64(),
                ),
            })
        } else {
            Ok(RenderDeadlineCheck::MissedCurrentPass {
                missed_pass: producer.pass,
                next_pass: producer.pass.next()?,
                onset_frame,
                producer_frame: producer.frame_in_pass,
                late_by_frames: FrameCount::new(
                    producer.frame_in_pass.as_u64() - onset_frame.as_u64(),
                ),
            })
        }
    }
}
