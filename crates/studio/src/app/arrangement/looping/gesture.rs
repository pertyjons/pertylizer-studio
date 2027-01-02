//! Draws, moves and resizes the loop by whole bars. Release makes one edit.
use super::*;
use crate::components::interval::{Geometry, Zone};
use sections::{Span, bar_at, reshaped};

pub(in crate::app::arrangement) struct Drag {
    /// The part of the loop that is held, or none to draw another.
    zone: Option<Zone>,
    pressed: Point,
    anchor: u64,
    target: u64,
    grid: Geometry,
    revision: ProjectRevision,
    /// None until it moves, since a click is something else.
    pub(super) span: Option<Span>,
}

impl Timeline {
    fn in_loop_strip(&self, g: Geometry, at: Point) -> bool {
        (START..START + STRIP).contains(&at.y())
            && (g.body.x()..g.body.x() + g.body.width()).contains(&at.x())
    }

    /// The part of the loop at `at` in the strip.
    fn loop_at(&self, g: Geometry, at: Point) -> Option<Zone> {
        let region = self.around.filter(|_| self.in_loop_strip(g, at))?;
        let [start, end] = [region.start, region.end].map(|at| column(at.as_u64()));
        (g.x(start) <= at.x() && at.x() < g.x(end)).then(|| g.zone(at, start, end))
    }

    pub(in crate::app::arrangement) fn loop_cursor(&self, at: Point) -> Option<CursorIcon> {
        Some(match self.loop_at(self.grid.get()?, at)? {
            Zone::Body => CursorIcon::Move,
            Zone::Start | Zone::End => CursorIcon::ResizeHorizontal,
        })
    }

    /// A press in the strip. False if it was elsewhere.
    pub(in crate::app::arrangement) fn loop_press(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<bool, RuntimeError> {
        let PointerKind::Press(button) = event.kind() else {
            return Ok(false);
        };
        let at = cx
            .to_local(event.position())
            .filter(|_| !event.is_outside());
        let (Some(at), Some(g), Some(page)) = (at, self.grid.get(), &self.page) else {
            return Ok(false);
        };
        if !self.in_loop_strip(g, at) {
            return Ok(false);
        }
        let (zone, revision) = (self.loop_at(g, at), page.revision);
        self.clicks.reset();
        if button == PointerButton::Secondary
            && zone.is_some()
            && let Some(menu) = self.looping.opener.get()
        {
            menu.open(Some(at), &cx.command_context(pert_ui::CommandSource::Menu))?;
        }
        if button == PointerButton::Primary {
            cx.request_focus();
            cx.capture_pointer()?;
            let bar = bar_at(&self.bars, g, at.x());
            self.loop_drag = Some(Drag {
                zone,
                pressed: at,
                anchor: bar,
                target: bar,
                grid: g,
                revision,
                span: None,
            });
        }
        Ok(true)
    }

    /// Goes on with a drag that began in the strip. False without one.
    pub(in crate::app::arrangement) fn loop_drag(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<bool, RuntimeError> {
        let Some(mut drag) = self.loop_drag.take() else {
            return Ok(false);
        };
        if let Some(at) = cx.to_local(event.position()) {
            let target = bar_at(&self.bars, drag.grid, at.x());
            let begins =
                drag.span.is_none() && at.distance(drag.pressed) >= pert_ui::DRAG_THRESHOLD;
            if target != drag.target || begins {
                drag.target = target;
                drag.span = self.loop_span(&drag);
            }
            if let Some((start, end)) = drag.span {
                let length = end.as_u64().saturating_sub(start.as_u64());
                let time = interval(&self.bars, start, length);
                self.tip.show(cx, at, format!("Loop\n{time}"))?;
            }
        }
        if event.kind() == PointerKind::Release(PointerButton::Primary) {
            self.tip.finish(cx);
            cx.release_pointer();
            self.finish_loop(&drag)?;
        } else {
            self.loop_drag = Some(drag);
        }
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }

    fn loop_span(&self, drag: &Drag) -> Option<Span> {
        let (bars, anchor, target) = (&self.bars, drag.anchor, drag.target);
        Some(match drag.zone {
            Some(zone) => {
                let own = self.around?;
                reshaped(bars, (own.start, own.end), zone, anchor, target)
            }
            None => {
                let (first, last) = (anchor.min(target), anchor.max(target));
                (bars.bar(first).start, bars.bar(last).end)
            }
        })
    }

    fn finish_loop(&self, drag: &Drag) -> Result<(), RuntimeError> {
        let Some((start, end)) = drag.span else {
            return match drag.zone {
                Some(_) => self.looping.switch(),
                None => self.message.set("Drag over the bars to loop".into()),
            };
        };
        let revision = self.owner.borrow().core.snapshot().revision();
        if self.grid.get() != Some(drag.grid) || revision != drag.revision {
            let text = "Timeline changed during drag";
            return self.message.set(Message::error(text));
        }
        self.looping.marks.apply(|_| Ok(around(start, end)))?;
        Ok(())
    }
}
