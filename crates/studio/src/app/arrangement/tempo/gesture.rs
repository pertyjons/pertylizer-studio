//! Adds, moves and tunes points. Release makes one edit.
use super::*;
use crate::components::drag::DragAxis;

/// How far from a point a press still takes it.
const REACH: f32 = 7.;

/// A drag changes the place or the tempo, whichever it starts along.
enum Along {
    Time(DragAxis),
    Tempo(DragAxis),
}

pub(in crate::app::arrangement) struct Drag {
    pressed: Point,
    along: Option<Along>,
    grid: Geometry,
    revision: ProjectRevision,
    /// The point as it was at the press.
    from: TempoChange,
    pub(super) index: usize,
    /// The tempo that the song would get.
    pub(super) points: Vec<TempoChange>,
    new: bool,
}

/// The beat nearest to a place in bars.
pub(super) fn beat(bar: f64) -> SongTick {
    let beats = BAR.as_u64() / SongTick::TICKS_PER_QUARTER;
    // Never negative, and the grid has at most u32::MAX bars.
    SongTick::new((bar * beats as f64).round().max(0.) as u64 * SongTick::TICKS_PER_QUARTER)
}

/// The point at `at`. A new one changes nothing that is heard yet.
pub(super) fn take(
    points: &mut Vec<TempoChange>,
    at: SongTick,
) -> Result<(usize, bool), TransportError> {
    match points.binary_search_by_key(&at, |point| point.at) {
        Ok(index) => Ok((index, false)),
        Err(index) => {
            let (bpm, shape) = heard(points, at)?;
            points.insert(index, TempoChange { at, bpm, shape });
            Ok((index, true))
        }
    }
}

/// Gives a point another place, or the nearest beat that is free between its neighbours.
pub(super) fn place(points: &mut [TempoChange], index: usize, to: SongTick) {
    if let Some((least, most)) = limits(points, index)
        && let Some(point) = points.get_mut(index)
    {
        point.at = SongTick::new(to.as_u64().clamp(least, most));
    }
}

fn limits(points: &[TempoChange], index: usize) -> Option<(u64, u64)> {
    let beat = SongTick::TICKS_PER_QUARTER;
    // The first point stays at the start of the song.
    let last = points.get(index.checked_sub(1)?)?;
    let least = (last.at.as_u64() / beat + 1) * beat;
    let most = points.get(index + 1).map_or(u64::MAX, |next| {
        (next.at.as_u64().div_ceil(beat) - 1) * beat
    });
    (least <= most).then_some((least, most))
}

impl Drag {
    fn follow(&mut self, at: Point, fine: bool) {
        let (right, up) = (at.x() - self.pressed.x(), self.pressed.y() - at.y());
        if self.along.is_none() && at.distance(self.pressed) >= pert_ui::DRAG_THRESHOLD {
            let time = right.abs() > up.abs();
            self.along = Some(if time {
                Along::Time(DragAxis::new(self.pressed.x(), x(self.grid, &self.from)))
            } else {
                Along::Tempo(DragAxis::new(self.pressed.y(), self.from.bpm.as_f64()))
            });
        }
        match &mut self.along {
            Some(Along::Time(axis)) => {
                let g = self.grid;
                let Some((first, last)) = limits(&self.points, self.index) else {
                    return;
                };
                let left = g.body.x().max(g.x(bars(first)));
                let right = (g.body.x() + g.body.width() - 0.01).min(g.x(bars(last)));
                if left <= right {
                    let x = axis.advance(at.x(), 1., fine, (left.into(), right.into())) as f32;
                    place(&mut self.points, self.index, beat(g.column(x)));
                }
            }
            Some(Along::Tempo(axis)) => {
                let tempo = axis.advance(at.y(), -1., fine, range(self.from.bpm));
                if let Some(point) = self.points.get_mut(self.index)
                    && let Ok(bpm) = TempoBpm::try_from(tempo)
                {
                    point.bpm = bpm;
                }
            }
            None => {}
        }
    }

    fn point(&self) -> TempoChange {
        self.points.get(self.index).copied().unwrap_or(self.from)
    }
}

impl Timeline {
    fn in_tempo_row(&self, g: Geometry, at: Point) -> bool {
        (TOP..g.body.y()).contains(&at.y())
            && (g.body.x()..g.body.x() + g.body.width()).contains(&at.x())
    }

    fn tempo_point_at(&self, g: Geometry, at: Point) -> Option<SongTick> {
        let away = |point: &TempoChange| (x(g, point) - at.x()).abs();
        let nearest = (self.tempo.points.iter()).min_by(|a, b| away(a).total_cmp(&away(b)))?;
        (self.in_tempo_row(g, at) && away(nearest) <= REACH).then_some(nearest.at)
    }

    pub(in crate::app::arrangement) fn tempo_cursor(&self, at: Point) -> Option<CursorIcon> {
        let point = self.tempo_point_at(self.grid.get()?, at);
        point.map(|_| CursorIcon::Move)
    }

    /// Opens the menu of the chosen point. False without one.
    pub(in crate::app::arrangement) fn tempo_menu(
        &self,
        cx: &EventContext,
        at: Option<Point>,
    ) -> Result<bool, RuntimeError> {
        let context = cx.command_context(pert_ui::CommandSource::Menu);
        if let Some(menu) = self.tempo.actions.opener.get()
            && self.tempo.shown
            && self.inspector.chosen_tempo()?.is_some()
        {
            menu.open(at, &context)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// A press in the row. False if it was elsewhere.
    pub(in crate::app::arrangement) fn tempo_press(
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
        if !self.in_tempo_row(g, at) {
            return Ok(false);
        }
        let found = self.tempo_point_at(g, at);
        match (button, found) {
            (PointerButton::Secondary, Some(found)) => {
                self.inspector.tempo(found)?;
                self.tempo_menu(cx, Some(at))?;
            }
            (PointerButton::Primary, _) => {
                cx.request_focus();
                let twice = self.clicks.press_event(cx, event) == Some(2);
                let mut points = self.tempo.points.clone();
                let place = found.unwrap_or_else(|| beat(g.column(at.x())));
                let (index, new) =
                    take(&mut points, place).map_err(pert_ui::ApplicationError::new)?;
                if twice && !new {
                    self.clicks.reset();
                    self.inspector.tempo(place)?;
                    self.tempo.actions.edit(cx)?;
                    return Ok(true);
                }
                cx.capture_pointer()?;
                self.tempo.drag = points.get(index).copied().map(|from| Drag {
                    pressed: at,
                    along: None,
                    grid: g,
                    revision,
                    from,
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
    pub(in crate::app::arrangement) fn tempo_drag(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<bool, RuntimeError> {
        let Some(mut drag) = self.tempo.drag.take() else {
            return Ok(false);
        };
        let at = cx.to_local(event.position());
        if let Some(at) = at {
            drag.follow(at, cx.modifiers().shift);
        }
        if event.kind() == PointerKind::Release(PointerButton::Primary) {
            self.tip.finish(cx);
            cx.release_pointer();
            self.finish_tempo(drag)?;
        } else {
            if let Some(at) = at
                && drag.along.is_some()
            {
                self.clicks.reset();
                let point = drag.point();
                let place = crate::app::phrase::position_label(point.at.as_u64());
                let text = format!("{} BPM\n{place}", label(point.bpm));
                self.tip.show(cx, at, text)?;
            }
            self.tempo.drag = Some(drag);
        }
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }

    fn finish_tempo(&self, drag: Drag) -> Result<(), RuntimeError> {
        let (point, marks) = (drag.point(), &self.tempo.actions.marks);
        let revision = self.owner.borrow().core.snapshot().revision();
        // A click on a point only chooses it.
        if drag.new || point != drag.from {
            if self.grid.get() != Some(drag.grid) || revision != drag.revision {
                let text = "Timeline changed during drag";
                return self.message.set(Message::error(text));
            }
            if !marks.apply(|_| Ok(Op::SetTempoPoints(drag.points)))? {
                return Ok(());
            }
        }
        // Not at the press, since Inspector can open then and move the timeline.
        self.inspector.tempo_moved(drag.from.at, point.at)
    }
}
