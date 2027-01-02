//! Adds, moves and tunes changes. Release makes one edit.
use super::{
    super::bars::{time_at, x},
    *,
};
use crate::components::drag::DragAxis;

/// A drag changes the place or the value, whichever it starts along.
enum Along {
    Time(DragAxis),
    Value(DragAxis),
}

pub(super) struct Drag<C> {
    pressed: Point,
    along: Option<Along>,
    grid: Geometry,
    revision: ProjectRevision,
    bars: SongBars,
    /// The change as it was at the press, and the place in the row that a drag moves.
    from: C,
    x: f32,
    pub(super) index: usize,
    /// The changes that the song would get.
    pub(super) points: Vec<C>,
    new: bool,
}

/// The change at `at`. A new one alters nothing that is heard yet.
pub(in crate::app::arrangement) fn take<C: Change>(
    points: &mut Vec<C>,
    at: SongTick,
) -> Result<(usize, bool), Error> {
    match points.binary_search_by_key(&at, C::at) {
        Ok(index) => Ok((index, false)),
        Err(index) => {
            points.insert(index, C::heard(points, at)?);
            Ok((index, true))
        }
    }
}

/// Gives a change another place, or the nearest one that is free between its neighbours.
pub(in crate::app::arrangement) fn place<C: Change>(
    points: &mut [C],
    index: usize,
    to: SongTick,
    bars: &SongBars,
) {
    if let Some((least, most)) = limits(points, index, bars)
        && let Some(point) = points.get_mut(index)
    {
        point.move_to(to.clamp(least, most));
    }
}

/// The first and the last place that is free. None for the first change, which stays at the
/// start of the song.
fn limits<C: Change>(points: &[C], index: usize, bars: &SongBars) -> Option<(SongTick, SongTick)> {
    let last = points.get(index.checked_sub(1)?)?;
    let least = C::STEP.next(bars, last.at());
    let most = points
        .get(index + 1)
        .map_or(SongTick::new(u64::MAX), |next| {
            let before = next.at().as_u64().saturating_sub(1);
            C::STEP.start(bars, SongTick::new(before))
        });
    (least <= most).then_some((least, most))
}

impl<C: Change> Drag<C> {
    fn follow(&mut self, at: Point, fine: bool) {
        if self.along.is_none() && at.distance(self.pressed) >= pert_ui::DRAG_THRESHOLD {
            let (right, up) = (at.x() - self.pressed.x(), self.pressed.y() - at.y());
            self.along = if right.abs() > up.abs() {
                let free = limits(&self.points, self.index, &self.bars);
                free.map(|_| Along::Time(DragAxis::new(self.pressed.x(), self.x)))
            } else {
                let tuning = self.from.tuning();
                tuning.map(|(value, _)| Along::Value(DragAxis::new(self.pressed.y(), value)))
            };
        }
        match &mut self.along {
            Some(Along::Time(axis)) => {
                let g = self.grid;
                let Some((first, last)) = limits(&self.points, self.index, &self.bars) else {
                    return;
                };
                let own = self.from.at();
                let (left, right) = if self.new {
                    // A new meter goes to the bar under the pointer, so all of the last one
                    // counts.
                    let end = match C::STEP {
                        Step::Beat => x(g, last),
                        Step::Bar => x(g, self.bars.at(last).end) - 0.01,
                    };
                    (x(g, first), end)
                } else {
                    (x(g, first).min(self.x), x(g, last).max(self.x))
                };
                let left = left.max(g.body.x());
                let right = right.min(g.body.x() + g.body.width() - 0.01);
                if left > right {
                    return;
                }
                let at = axis.advance(at.x(), 1., fine, (left.into(), right.into())) as f32;
                let time = time_at(g, at);
                let to = if self.new {
                    C::STEP.pressed(&self.bars, time)
                } else {
                    C::STEP.nearest(&self.bars, time)
                };
                // Its own place need not be on a step that the others make, or in view.
                if !self.new && (at - self.x).abs() <= (at - x(g, to)).abs() {
                    if let Some(point) = self.points.get_mut(self.index) {
                        point.move_to(own);
                    }
                } else {
                    place(&mut self.points, self.index, to, &self.bars);
                }
            }
            Some(Along::Value(axis)) => {
                if let Some((_, limits)) = self.from.tuning()
                    && let Some(point) = self.points.get_mut(self.index)
                {
                    point.tune(axis.advance(at.y(), -1., fine, limits));
                }
            }
            None => {}
        }
    }

    fn point(&self) -> C {
        self.points.get(self.index).copied().unwrap_or(self.from)
    }
}

impl Timeline {
    fn in_row<C: Change>(&self, g: Geometry, at: Point) -> bool {
        let (top, row) = (C::top(self), C::row(self));
        (top..top + row.height()).contains(&at.y())
            && (g.body.x()..g.body.x() + g.body.width()).contains(&at.x())
    }

    fn change_at<C: Change>(&self, g: Geometry, at: Point) -> Option<SongTick> {
        if !self.in_row::<C>(g, at) {
            return None;
        }
        let (before, after) = C::REACH;
        let points = &C::row(self).points;
        let near = (0..points.len())
            .map(|index| (index, at.x() - stands(g, points, index)))
            .filter(|(_, away)| (-before..=after).contains(away));
        let (nearest, _) = near.min_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))?;
        points.get(nearest).map(C::at)
    }

    pub(in crate::app::arrangement) fn change_cursor<C: Change>(
        &self,
        at: Point,
    ) -> Option<CursorIcon> {
        let found = self.change_at::<C>(self.grid.get()?, at)?;
        let first = C::row(self).points.first()?;
        // Nothing moves the first meter.
        (found != first.at() || first.tuning().is_some()).then_some(CursorIcon::Move)
    }

    /// Opens the menu of the chosen change. False without one.
    pub(in crate::app::arrangement) fn change_menu<C: Change>(
        &self,
        cx: &EventContext,
        at: Option<Point>,
    ) -> Result<bool, RuntimeError> {
        let row = C::row(self);
        if let Some(menu) = row.actions.opener.get()
            && row.shown
            && row.actions.chosen()?.is_some()
        {
            menu.open(at, &cx.command_context(pert_ui::CommandSource::Menu))?;
            return Ok(true);
        }
        Ok(false)
    }

    /// What a key does with the chosen change. Nothing without one.
    pub(in crate::app::arrangement) fn change_key<C: Change>(
        &mut self,
        cx: &EventContext,
        key: KeyCode,
    ) -> Result<Option<InputOutcome>, RuntimeError> {
        let row = C::row(self);
        if !row.shown || row.chosen.is_none() || self.grid.panning() {
            return Ok(None);
        }
        match key {
            KeyCode::Escape => self.inspector.leave_mark()?,
            KeyCode::Delete => row.actions.remove()?,
            KeyCode::Enter | KeyCode::F2 => row.actions.edit(cx)?,
            _ => return self.grid.key(cx, key).map(Some),
        }
        Ok(Some(InputOutcome::Handled))
    }

    /// A press in the row. False if it was elsewhere.
    pub(in crate::app::arrangement) fn change_press<C: Change>(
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
        let revision = page.revision;
        if !self.in_row::<C>(g, at) {
            return Ok(false);
        }
        let found = self.change_at::<C>(g, at);
        match (button, found) {
            (PointerButton::Secondary, Some(found)) => {
                self.inspector.choose_change(C::KIND, found)?;
                self.change_menu::<C>(cx, Some(at))?;
            }
            (PointerButton::Primary, _) => {
                cx.request_focus();
                let twice = self.clicks.press_event(cx, event) == Some(2);
                let mut points = C::row(self).points.clone();
                let place =
                    found.unwrap_or_else(|| C::STEP.pressed(&self.bars, time_at(g, at.x())));
                let (index, new) =
                    take(&mut points, place).map_err(pert_ui::ApplicationError::from)?;
                if twice && !new {
                    self.clicks.reset();
                    self.inspector.choose_change(C::KIND, place)?;
                    C::row(self).actions.edit(cx)?;
                    return Ok(true);
                }
                cx.capture_pointer()?;
                let bars = C::bars(&points, index, &self.bars);
                // A new meter is in the bar under the pointer, and not at a line beside it.
                let x = if new && matches!(C::STEP, Step::Bar) {
                    at.x()
                } else {
                    stands(g, &points, index)
                };
                C::row_mut(self).drag = points.get(index).copied().map(|from| Drag {
                    pressed: at,
                    along: None,
                    grid: g,
                    revision,
                    bars,
                    from,
                    x,
                    index,
                    points,
                    new,
                });
                cx.invalidate(Invalidation::Paint);
            }
            _ => {}
        }
        Ok(true)
    }

    /// Goes on with a drag that began in the row. False without one.
    pub(in crate::app::arrangement) fn change_drag<C: Change>(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<bool, RuntimeError> {
        let Some(mut drag) = C::row_mut(self).drag.take() else {
            return Ok(false);
        };
        let at = cx.to_local(event.position());
        if let Some(at) = at {
            drag.follow(at, cx.modifiers().shift);
            // Not a click, also where nothing can move.
            if at.distance(drag.pressed) >= pert_ui::DRAG_THRESHOLD {
                self.clicks.reset();
            }
        }
        if event.kind() == PointerKind::Release(PointerButton::Primary) {
            self.tip.finish(cx);
            cx.release_pointer();
            self.finish_change(drag)?;
        } else {
            if let Some(at) = at
                && drag.along.is_some()
            {
                let point = drag.point();
                let place = match C::STEP {
                    Step::Beat => point.at(),
                    // The bar that it begins, also when it cuts the one before it short.
                    Step::Bar => drag.bars.first_from(point.at()).start,
                };
                let place = bars::label(&drag.bars, place);
                self.tip
                    .show(cx, at, format!("{}\n{place}", point.label()))?;
            }
            C::row_mut(self).drag = Some(drag);
        }
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }

    fn finish_change<C: Change>(&self, drag: Drag<C>) -> Result<(), RuntimeError> {
        let (point, marks) = (drag.point(), &C::row(self).actions.marks);
        let revision = self.owner.borrow().core.snapshot().revision();
        // A click on one only chooses it.
        if drag.new || point != drag.from {
            if self.grid.get() != Some(drag.grid) || revision != drag.revision {
                let text = "Timeline changed during drag";
                return self.message.set(Message::error(text));
            }
            if !marks.apply(|_| Ok(C::edit(drag.points)))? {
                return Ok(());
            }
        }
        // Not at the press, since Inspector can open then and move the timeline.
        (self.inspector).change_moved(C::KIND, drag.from.at(), point.at())
    }
}
