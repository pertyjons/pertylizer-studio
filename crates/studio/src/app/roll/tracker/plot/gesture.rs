use super::*;
use crate::document::Error;

impl Roll {
    fn plot_edit(&self, edit: Result<Option<Op>, Error>) -> Result<(), RuntimeError> {
        match edit {
            Ok(Some(op)) => self.apply(op),
            Ok(None) => Ok(()),
            Err(error) => self.message.set(Message::error(error)),
        }
    }

    pub(in crate::app::roll::tracker) fn plot_pointer(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
        at: Point,
    ) -> Result<bool, RuntimeError> {
        let Ok(bar) = &self.bar else { return Ok(false) };
        let t = &mut self.tracker;
        let kind = event.kind();
        let stale = || -> Result<bool, RuntimeError> {
            Ok(self.selected.get()? != Some(bar.id)
                || self.owner.borrow().core.snapshot().revision() != bar.source.revision())
        };
        if let Some(mut drag) = t.plot.drag.take() {
            cx.invalidate(Invalidation::Paint);
            if stale()? {
                cx.release_pointer();
                self.message.set("Pattern changed. Try again".into())?;
                return Ok(true);
            }
            t.plot.hover = Some(at);
            let lane = &t.automation.lanes[drag.slot];
            let grid = drag.grid;
            let dx = at.x() - drag.start.x();
            let dy = at.y() - drag.start.y();
            let ticks = if dy.abs() < 3. {
                0.
            } else {
                grid.tick(at.y()) - grid.tick(drag.start.y())
            };
            let pull = if dx.abs() < 3. {
                0.
            } else if lane.stepped() {
                (at.x() - grid.left) / grid.width
                    - ((drag.start.x() - grid.left) / grid.width).round()
            } else {
                dx / grid.width * if drag.fine { 0.1 } else { 1. }
            };
            drag.preview = lane
                .preview(drag.handle, ticks, grid.step, pull)
                .map_err(pert_ui::ApplicationError::from)?;
            if kind == PointerKind::Release(PointerButton::Primary) {
                cx.release_pointer();
                let edit = lane.finish(&drag.preview);
                self.plot_edit(edit)?;
            } else {
                t.plot.drag = Some(drag);
            }
            return Ok(true);
        }
        let located = t.visible_lanes().find_map(|(slot, _, x, w)| {
            let grid = Grid::new(t, bar, x, w)?;
            grid.contains(at).then_some((slot, grid))
        });
        let hover = located
            .filter(|_| kind != PointerKind::Leave && !event.is_outside())
            .map(|_| at);
        if t.plot.hover != hover {
            t.plot.hover = hover;
            cx.invalidate(Invalidation::Paint);
        }
        let PointerKind::Press(button) = kind else {
            if matches!(kind, PointerKind::Scroll(_)) {
                t.plot.clicks.reset();
            }
            return Ok(false);
        };
        let Some((slot, grid)) = located else {
            t.plot.clicks.reset();
            return Ok(false);
        };
        if stale()? {
            self.message.set("Pattern changed. Try again".into())?;
            return Ok(true);
        }
        let lane = &t.automation.lanes[slot];
        let hit = grid.hit(lane, at);
        if button == PointerButton::Secondary {
            t.plot.clicks.reset();
            if let Some(Handle::Knot(index)) = hit {
                let edit = lane.remove_point(index);
                self.plot_edit(edit)?;
            }
            return Ok(true);
        }
        if button != PointerButton::Primary {
            return Ok(false);
        }
        let fine = cx.modifiers().shift;
        if let Some(handle) = hit {
            t.plot.clicks.reset();
            cx.capture_pointer()?;
            t.plot.drag = Some(Pull {
                slot,
                handle,
                grid,
                start: at,
                fine,
                preview: lane.clone(),
            });
        } else if !fine && t.plot.clicks.press_event(cx, event) == Some(2) {
            t.plot.clicks.reset();
            let edit = lane.add_point(
                grid.tick(at.y()),
                grid.step,
                (at.x() - grid.left) / grid.width,
            );
            self.plot_edit(edit)?;
            return Ok(true);
        }
        // The ordinary press still places the row cursor and disables Follow.
        Ok(false)
    }
}
