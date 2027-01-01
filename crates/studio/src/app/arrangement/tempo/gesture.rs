//! Adds, moves and tunes points. Release makes one edit.
use super::*;
use crate::components::interval::Geometry;

/// How far from a point a press still takes it.
const REACH: f32 = 7.;

/// A drag changes the place or the tempo, whichever it starts along.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Along {
    Time,
    Tempo,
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
            let (tempo, shape) = heard(points, at)?;
            let bpm = TempoBpm::try_from((tempo.as_f64() * 100.).round() / 100.)?;
            points.insert(index, TempoChange { at, bpm, shape });
            Ok((index, true))
        }
    }
}

/// Gives a point another place, if it stays between its neighbours.
pub(super) fn place(points: &mut [TempoChange], index: usize, to: SongTick) {
    let after = index.checked_sub(1).and_then(|last| points.get(last));
    let free = after.is_some_and(|last| last.at < to)
        && points.get(index + 1).is_none_or(|next| to < next.at);
    if let Some(point) = points.get_mut(index).filter(|_| free) {
        point.at = to;
    }
}

impl Drag {
    fn follow(&mut self, at: Point) {
        let (right, up) = (at.x() - self.pressed.x(), self.pressed.y() - at.y());
        if self.along.is_none() && at.distance(self.pressed) >= pert_ui::DRAG_THRESHOLD {
            let time = self.index > 0 && right.abs() > up.abs();
            self.along = Some(if time { Along::Time } else { Along::Tempo });
        }
        match self.along {
            Some(Along::Time) => {
                let g = self.grid;
                let x = g.x(bars(self.from.at.as_u64())) + right;
                let x = x.clamp(g.body.x(), g.body.x() + g.body.width() - 0.01);
                place(&mut self.points, self.index, beat(g.column(x)));
            }
            Some(Along::Tempo) => {
                // A pixel is one beat per minute, also outside the row.
                let (least, most) = range(self.from.bpm);
                let tempo = (self.from.bpm.as_f64() + f64::from(up)).round();
                if let Some(point) = self.points.get_mut(self.index)
                    && let Ok(bpm) = TempoBpm::try_from(tempo.clamp(least, most))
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
        let away = |point: &TempoChange| (g.x(bars(point.at.as_u64())) - at.x()).abs();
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
        if let Some(menu) = self.tempo.tempo.opener.get()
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
                    self.tempo.tempo.edit(cx)?;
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
            drag.follow(at);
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
                let text = format!("{} BPM\n{place}", super::label(point.bpm));
                self.tip.show(cx, at, text)?;
            }
            self.tempo.drag = Some(drag);
        }
        cx.invalidate(Invalidation::Paint);
        Ok(true)
    }

    fn finish_tempo(&self, drag: Drag) -> Result<(), RuntimeError> {
        let (point, marks) = (drag.point(), &self.tempo.tempo.marks);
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
        self.inspector.tempo(point.at)
    }
}
