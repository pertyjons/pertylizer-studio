//! Pointer gestures on Tracker cells.
use super::*;

/// How far a wheel event moves. A zero delta stays in place.
fn steps(delta: f32, distance: isize) -> isize {
    if delta == 0. {
        0
    } else if delta < 0. {
        -distance
    } else {
        distance
    }
}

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
                if cx.modifiers().shift || delta.x().abs() > delta.y().abs() {
                    // Some systems have already turned Shift+wheel sideways.
                    let dx = if cx.modifiers().shift && delta.y() != 0. {
                        delta.y()
                    } else {
                        delta.x()
                    };
                    t.left = t
                        .leftmost()
                        .saturating_add_signed(steps(dx, 1))
                        .min(t.max_left());
                } else {
                    t.first = t
                        .top(bar)
                        .saturating_add_signed(steps(delta.y(), 3))
                        .min(t.count(bar).saturating_sub(t.rows.get()));
                }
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
                let offset = (at.y() / ROW) as usize - 1;
                let row = t.top(bar) + offset;
                if offset >= t.rows.get() || row >= t.count(bar) {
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
