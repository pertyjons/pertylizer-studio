//! Pointer gestures on the curve.
use super::*;
use crate::app::curves::lane::{between, shape_after, shifted};

impl Editor {
    pub(super) fn pointer_gesture(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let local = cx.to_local(event.position());
        self.pointer = local.filter(|_| !event.is_outside() && event.kind() != PointerKind::Leave);
        if let Some((_, to, _)) = &mut self.band {
            *to = local.unwrap_or(*to);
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
                drag.away |= x.abs() >= SLIP || y.abs() >= SLIP;
                self.update_drag(&mut drag, at, cx.modifiers().shift)?;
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
            let tick = SongTick::new(sheet.ticks(column).floor() as u64);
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
                if cx.modifiers().shift && handle.is_none() {
                    cx.capture_pointer()?;
                    self.band = Some((at, at, g));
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
                let time = self.time_at(g, at);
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
        // Defer Shift-click until release so Shift-drag can start in fine mode.
        let toggle = cx.modifiers().shift && matches!(handle, Handle::Knot(_));
        if !created && !toggle {
            (self.curves.picked).set(Picked::group(plot.lane.id, &points, &group))?;
        }
        cx.capture_pointer()?;
        self.drag = Some(Drag {
            revision: inputs.revision,
            lane: plot.lane.id,
            motion: Motion::new(&points, handle, &group, &self.steps(), self.end),
            toggle,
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
    fn update_drag(&self, drag: &mut Drag, at: Point, fine: bool) -> Result<(), RuntimeError> {
        let Ok(plot) = &self.plot else {
            drag.current.clone_from(&drag.origin);
            return Ok(());
        };
        let g = drag.grid;
        let height = Self::value_height(g);
        let stepped = plot.scale.stepped();
        let up = if stepped {
            0.
        } else {
            let slip = if drag.group.len() > 1 || (drag.toggle && !drag.away) {
                SLIP
            } else {
                0.
            };
            drag.motion
                .value(drag.start.y(), at.y(), -height, fine, slip)
        };
        match drag.handle {
            Handle::Bend(index) => {
                let mut points = drag.origin.clone();
                if let (Some(point), Some(to)) = (points.get_mut(index), drag.origin.get(index + 1))
                {
                    point.curve = shape::bent(point, to, up);
                }
                drag.current = points;
            }
            Handle::Knot(index) => {
                let Some(origin) = drag.origin.get(index) else {
                    drag.current.clone_from(&drag.origin);
                    return Ok(());
                };
                let mut time = origin.at;
                // A new point follows the pointer from its unsnapped position.
                let offset = if drag.created {
                    self.sheet.ticks(g.column(drag.start.x())) - origin.at.as_u64() as f64
                } else {
                    0.
                };
                let delta = drag.motion.time(
                    drag.start.x(),
                    at.x(),
                    self.sheet.ticks(1.) / f64::from(g.width()),
                    fine,
                    offset,
                );
                if drag.toggle && !drag.away {
                    return Ok(());
                }
                if delta != 0. {
                    let wanted = self.steps().nearest(origin.at.as_u64() as f64 + delta);
                    time = between(
                        &drag.origin,
                        &drag.group,
                        index,
                        wanted,
                        &self.steps(),
                        self.end,
                    );
                }
                let level = if stepped {
                    ((at.y() - drag.start.y()).abs() >= SLIP).then(|| Self::level(g, at.y()))
                } else {
                    (up != 0.).then(|| shape::level(origin) + up)
                };
                drag.current = shifted(&drag.origin, &drag.group, index, time, level, plot.scale)
                    .map_err(crate::document::app_error)?;
            }
        }
        Ok(())
    }

    fn readout(&self, drag: &Drag) -> Option<String> {
        let scale = self.plot.as_ref().ok()?.scale;
        match drag.handle {
            Handle::Knot(index) => drag.current.get(index).map(|point| {
                let value = scale.text(shape::level(point));
                format!("{} · {value}", self.time(point.at))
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
        if drag.toggle
            && !drag.away
            && let Handle::Knot(index) = drag.handle
        {
            return self.pick(&(&self.selected ^ &Group::from([index])));
        }
        if drag.created || drag.current != drag.origin {
            if self.write(drag.revision, &drag.current)? {
                let moved = Picked::group(drag.lane, &drag.current, &drag.group);
                self.curves.picked.set(moved)?;
            }
        } else if !drag.away {
            // A click on one of several points selects it alone. Points that a drag could
            // not move stay selected.
            let (Handle::Knot(index) | Handle::Bend(index)) = drag.handle;
            self.pick(&Group::from([index]))?;
        }
        Ok(())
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
