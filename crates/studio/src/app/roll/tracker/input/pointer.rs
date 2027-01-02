//! Pointer gestures on Tracker cells.
use super::*;

impl Roll {
    pub(in crate::app::roll) fn tracker_pointer(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let (Some(at), Ok(bar)) = (cx.to_local(event.position()), &self.bar) else {
            return Ok(InputOutcome::Ignored);
        };
        let t = &mut self.tracker;
        if t.pending.is_some() {
            return Ok(InputOutcome::Handled);
        }
        if matches!(event.kind(), PointerKind::Press(_)) {
            t.scroll.stop();
        }
        if !t.pulling() && t.navigate(cx, event, at, bar, &self.options.follow)? {
            return Ok(InputOutcome::Handled);
        }
        if self.plot_pointer(cx, event, at)? {
            return Ok(InputOutcome::Handled);
        }
        let (t, Ok(bar)) = (&mut self.tracker, &self.bar) else {
            return Ok(InputOutcome::Ignored);
        };
        match event.kind() {
            // A positive delta points towards later rows and voices.
            PointerKind::Scroll(delta) => {
                self.options.follow.set(false)?;
                t.scroll = t.origin(bar);
                t.scroll.wheel(delta, cx, t.last_top(bar))?;
                t.scroll = t.origin(bar);
            }
            PointerKind::Press(PointerButton::Primary) => {
                let slot = t.slots().find(|(_, x, w)| at.x() >= *x && at.x() < x + w);
                if at.x() >= GUTTER && slot.is_none() {
                    return Ok(InputOutcome::Handled);
                }
                let lanes = t.lane_count();
                let lane = slot.map(|(slot, ..)| slot).filter(|slot| *slot < lanes);
                let column = slot.and_then(|(slot, x, w)| Some((slot.checked_sub(lanes)?, x, w)));
                if at.y() < ROW {
                    if let Some((v, _, _)) = column
                        && t.column_mode != ColumnMode::Compact
                    {
                        if !t.folded.remove(&v) {
                            t.folded.insert(v);
                        }
                        if t.voice == v {
                            t.field = 0;
                            t.digits.clear();
                        }
                        t.reveal();
                        cx.invalidate(Invalidation::Paint);
                    }
                    return Ok(InputOutcome::Handled);
                }
                let offset = ((at.y() - t.origin(bar).y(ROW)) / ROW) as usize;
                let row = t.top(bar) + offset;
                if !t.shown(bar).contains(&row) {
                    return Ok(InputOutcome::Handled);
                }
                // A range stays in the voices or in one lane.
                let same = lane.is_some() || column.is_some();
                let extend = !t.pulling() && cx.modifiers().shift && (!same || lane == t.lane());
                t.origin =
                    extend.then_some(t.origin.unwrap_or((anchor(t.cursor, t.spacing), t.voice)));
                t.cursor = t.tick(row);
                if let Some(lane) = lane {
                    self.enter_lane(cx, lane)?;
                    return Ok(InputOutcome::Handled);
                }
                if let Some((v, x, _)) = column {
                    t.voice = v;
                    t.field = (1..paint::OFFSETS.len())
                        .take_while(|&i| t.field_x(v, i) <= at.x() - x)
                        .count();
                    self.leave_lane()?;
                }
                self.tracker.automation.stepping = false;
                self.cursor_changed()?;
                self.tell_lane()?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
}
