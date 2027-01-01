//! Pointer gestures on the curve.
use super::*;
use crate::app::curves::lane::{between, shape_after, shifted, snapped};

impl Editor {
    pub(super) fn pointer_gesture(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let local = cx.to_local(event.position());
        self.pointer = local.filter(|_| !event.is_outside() && event.kind() != PointerKind::Leave);
        if let Some((from, _, g)) = self.band {
            if let Some(at) = local {
                self.band = Some((from, at, g));
            }
            if event.kind() == PointerKind::Release(PointerButton::Primary) {
                cx.release_pointer();
                self.pick_band()?;
            }
            cx.invalidate(Invalidation::Paint);
            return Ok(InputOutcome::Handled);
        }
        if let Some(mut drag) = self.drag.take() {
            if let Some(at) = local {
                let (x, y) = (at.x() - drag.start.x(), at.y() - drag.start.y());
                drag.away |= x.abs() >= 3. || y.abs() >= 3.;
                drag.current = self.dragged(&drag, at)?;
            }
            if event.kind() == PointerKind::Release(PointerButton::Primary) {
                self.tip.finish(cx);
                cx.release_pointer();
                self.commit(drag)?;
            } else {
                if let (Some(at), Some(text)) = (local, self.readout(&drag)) {
                    self.tip.show(cx, at, text)?;
                }
                self.drag = Some(drag);
            }
            cx.invalidate(Invalidation::Paint);
            return Ok(InputOutcome::Handled);
        }
        let message = &self.curves.message;
        let pattern = (self.inputs.as_ref())
            .is_some_and(|inputs| matches!(inputs.subject, Subject::Pattern(_)));
        let (sheet, audition) = (self.sheet, &self.audition);
        if self.grid.navigate(cx, event, &self.follow, |column| {
            // Round down to the containing tick. The grid spans at most u32::MAX columns.
            if pattern {
                return message.set("Use the ruler in the Arrangement to seek".into());
            }
            let tick = SongTick::new((column * sheet.unit.as_u64() as f64).floor() as u64);
            if !audition.seek_song(tick)? {
                message.set("Start arrangement playback to seek".into())?;
            }
            Ok(())
        })? {
            return Ok(InputOutcome::Handled);
        }
        let hit = match (self.pointer, self.grid.get()) {
            (Some(at), Some(g)) => Some((g, at, self.hit(g, at)?)),
            _ => None,
        };
        match event.kind() {
            PointerKind::Press(PointerButton::Primary) => {
                let Some((g, at, handle)) = hit.filter(|(g, at, _)| g.body.contains(*at)) else {
                    return Ok(InputOutcome::Ignored);
                };
                if cx.modifiers().shift {
                    if let Some(Handle::Knot(index)) = handle {
                        self.toggle(index)?;
                    } else {
                        cx.capture_pointer()?;
                        self.band = Some((at, at, g));
                    }
                } else {
                    self.press(cx, g, at, handle)?;
                }
            }
            PointerKind::Press(PointerButton::Secondary) => {
                let Some((_, _, Some(Handle::Knot(index)))) = hit else {
                    return Ok(InputOutcome::Ignored);
                };
                self.remove(&Group::from([index]))?;
            }
            PointerKind::Move | PointerKind::Leave => {
                if self.pointer.is_some() && self.curves.opened.take() {
                    cx.request_focus();
                }
                let hovered = hit.and_then(|(_, _, handle)| handle);
                if hovered != self.hovered {
                    self.hovered = hovered;
                    cx.invalidate(Invalidation::Paint);
                }
                return Ok(InputOutcome::Ignored);
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    /// Takes hold of a handle, or of a new point where the curve has none.
    fn press(
        &mut self,
        cx: &mut EventContext,
        g: Geometry,
        at: Point,
        handle: Option<Handle>,
    ) -> Result<(), RuntimeError> {
        let (Ok(plot), Some(inputs)) = (&self.plot, &self.inputs) else {
            return Ok(());
        };
        let mut points = plot.lane.points.clone();
        let (handle, created) = match handle {
            Some(handle) => (handle, false),
            None => {
                let ticks = g.column(at.x()) * self.sheet.unit.as_u64() as f64;
                let time = snapped(ticks, self.snap).min(self.end);
                match points.binary_search_by_key(&time, |point| point.at) {
                    // Another point has that time already.
                    Ok(index) => (Handle::Knot(index), false),
                    Err(index) => {
                        let curve = shape_after(&points[..index], plot.scale.stepped());
                        let value = (plot.scale.value(Self::level(g, at.y())))
                            .map_err(pert_ui::ApplicationError::from)?;
                        points.insert(
                            index,
                            Knot {
                                at: time,
                                value,
                                curve,
                            },
                        );
                        (Handle::Knot(index), true)
                    }
                }
            }
        };
        let (Handle::Knot(index) | Handle::Bend(index)) = handle;
        // A selected point takes the others with it.
        let group =
            if matches!(handle, Handle::Knot(_)) && !created && self.selected.contains(&index) {
                self.selected.clone()
            } else {
                Group::from([index])
            };
        if !created {
            (self.curves.picked).set(Picked::group(plot.lane.id, &points, &group))?;
        }
        cx.capture_pointer()?;
        self.drag = Some(Drag {
            revision: inputs.revision,
            lane: plot.lane.id,
            handle,
            group,
            start: at,
            grid: g,
            current: points.clone(),
            origin: points,
            created,
            away: false,
        });
        Ok(())
    }

    /// The points as the drag leaves them, measured from the press so that a grab
    /// beside a handle does not move it.
    fn dragged(&self, drag: &Drag, at: Point) -> Result<Vec<Knot>, RuntimeError> {
        let mut points = drag.origin.clone();
        let Ok(plot) = &self.plot else {
            return Ok(points);
        };
        let g = drag.grid;
        let up = Self::level(g, at.y()) - Self::level(g, drag.start.y());
        match drag.handle {
            Handle::Bend(index) => {
                if let (Some(from), Some(to)) = (drag.origin.get(index), drag.origin.get(index + 1))
                    && let Some(point) = points.get_mut(index)
                {
                    point.curve = shape::bent(from, to, up);
                }
            }
            Handle::Knot(index) => {
                let Some(origin) = drag.origin.get(index) else {
                    return Ok(points);
                };
                let mut time = origin.at;
                // A small sideways slip while setting a value keeps the time.
                if (at.x() - drag.start.x()).abs() >= 3. {
                    // A new point was snapped away from the pointer, so it follows the
                    // pointer itself.
                    let column = if drag.created {
                        g.column(at.x())
                    } else {
                        let moved = g.column(at.x()) - g.column(drag.start.x());
                        self.sheet.column(origin.at) + moved
                    };
                    let ticks = column * self.sheet.unit.as_u64() as f64;
                    let wanted = snapped(ticks, self.snap);
                    time = between(
                        &drag.origin,
                        &drag.group,
                        index,
                        wanted,
                        self.snap,
                        self.end,
                    );
                }
                // A switch turns over where the pointer passes the middle. Several points
                // keep their values through a small slip, as they keep their time.
                let stepped = plot.scale.stepped();
                let slipped =
                    (at.y() - drag.start.y()).abs() < 3. && (stepped || drag.group.len() > 1);
                let level = if drag.created || stepped {
                    Self::level(g, at.y())
                } else {
                    shape::level(origin) + up
                };
                let level = (up != 0. && !slipped).then_some(level);
                points = shifted(&drag.origin, &drag.group, index, time, level, plot.scale)
                    .map_err(pert_ui::ApplicationError::from)?;
            }
        }
        Ok(points)
    }

    fn readout(&self, drag: &Drag) -> Option<String> {
        let scale = self.plot.as_ref().ok()?.scale;
        match drag.handle {
            Handle::Knot(index) => drag.current.get(index).map(|point| {
                let value = scale.text(shape::level(point));
                format!("{} · {value}", Self::time(point.at))
            }),
            Handle::Bend(index) => drag.current.get(index).map(|point| match point.curve {
                AutomationCurve::Exponential(strength) => {
                    format!("Bend {:+.0}%", f32::from(strength.as_i8()) / 1.27)
                }
                _ => "Straight".to_owned(),
            }),
        }
    }

    fn commit(&mut self, drag: Drag) -> Result<(), RuntimeError> {
        let (Handle::Knot(index) | Handle::Bend(index)) = drag.handle;
        if !drag.created && drag.current == drag.origin {
            // Points that could not move stay selected.
            if drag.away {
                return Ok(());
            }
            // A click on one of several points selects it alone.
            let one = Picked::group(drag.lane, &drag.origin, &Group::from([index]));
            return self.curves.picked.set(one);
        }
        if self.write(drag.revision, &drag.current)? {
            let moved = Picked::group(drag.lane, &drag.current, &drag.group);
            self.curves.picked.set(moved)?;
        }
        Ok(())
    }

    /// Adds a point to the selected ones, or takes it from them.
    fn toggle(&self, index: usize) -> Result<(), RuntimeError> {
        let mut group = self.selected.clone();
        if !group.remove(&index) {
            group.insert(index);
        }
        self.pick(&group)
    }

    /// Adds the points inside the rectangle to the selected ones.
    fn pick_band(&mut self) -> Result<(), RuntimeError> {
        let Some((from, to, g)) = self.band.take() else {
            return Ok(());
        };
        let area = Rect::from_corners(from, to)?.intersection(g.body);
        // Both edges count, because the last point of a pattern lies on the right one.
        let inside = |at: Point| {
            (area.x()..=area.x() + area.width()).contains(&at.x())
                && (area.y()..=area.y() + area.height()).contains(&at.y())
        };
        let mut group = self.selected.clone();
        for (index, point) in self.points().iter().enumerate() {
            if inside(self.place(g, point)?) {
                group.insert(index);
            }
        }
        self.pick(&group)
    }
}
