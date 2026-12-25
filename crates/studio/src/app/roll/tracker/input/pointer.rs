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
        if t.navigate(cx, event, at, bar, &self.options.follow)? {
            return Ok(InputOutcome::Handled);
        }
        match event.kind() {
            PointerKind::Scroll(delta) => {
                self.options.follow.set(false)?;
                if cx.modifiers().shift || delta.x().abs() > delta.y().abs() {
                    let dx = if cx.modifiers().shift {
                        delta.y()
                    } else {
                        delta.x()
                    };
                    t.left = t
                        .leftmost()
                        .saturating_add_signed(if dx < 0. { 1 } else { -1 })
                        .min(t.max_left());
                } else {
                    t.first = t
                        .top(bar)
                        .saturating_add_signed(if delta.y() < 0. { 3 } else { -3 })
                        .min(t.count(bar).saturating_sub(t.rows.get()));
                }
            }
            PointerKind::Press(PointerButton::Primary) => {
                let column = t.visible().find(|(_, x, w)| at.x() >= *x && at.x() < x + w);
                if at.x() >= GUTTER && column.is_none() {
                    return Ok(InputOutcome::Handled);
                }
                if at.y() < ROW {
                    if let Some((v, _, _)) = column
                        && !t.compact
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
                t.origin = cx
                    .modifiers()
                    .shift
                    .then_some(t.origin.unwrap_or((anchor(t.cursor, t.spacing), t.voice)));
                t.cursor = t.tick(row);
                if let Some((v, x, _)) = column {
                    t.voice = v;
                    t.field = (1..paint::OFFSETS.len())
                        .take_while(|&i| t.field_x(v, i) <= at.x() - x)
                        .count();
                }
                self.cursor_changed()?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
}
