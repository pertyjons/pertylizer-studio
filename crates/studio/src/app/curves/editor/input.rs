//! Pointer and keyboard gestures on the curve.
use super::*;
use crate::app::curves::lane::{between, snapped};

impl Editor {
    pub(super) fn pointer_gesture(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let local = cx.to_local(event.position());
        if let Some(mut drag) = self.drag.take() {
            if let Some(at) = local {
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
        let hit = match (local, self.grid.get()) {
            (Some(at), Some(g)) if !event.is_outside() && event.kind() != PointerKind::Leave => {
                Some((g, at, self.hit(g, at)?))
            }
            _ => None,
        };
        match event.kind() {
            PointerKind::Press(PointerButton::Primary) => {
                let Some((g, at, handle)) = hit.filter(|(g, at, _)| g.body.contains(*at)) else {
                    return Ok(InputOutcome::Ignored);
                };
                self.press(cx, g, at, handle)?;
            }
            PointerKind::Press(PointerButton::Secondary) => {
                let Some((_, _, Some(Handle::Knot(index)))) = hit else {
                    return Ok(InputOutcome::Ignored);
                };
                self.remove(index)?;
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
                let ticks = g.column(at.x()) * self.sheet.unit.as_u64() as f64;
                let time = snapped(ticks, self.snap).min(self.end);
                match points.binary_search_by_key(&time, |point| point.at) {
                    // Another point has that time already.
                    Ok(index) => (Handle::Knot(index), false),
                    Err(index) => {
                        let before = index.checked_sub(1).and_then(|before| points.get(before));
                        let holds = plot.scale.stepped()
                            || before.is_some_and(|point| point.curve == AutomationCurve::Step);
                        let value = (plot.scale.value(Self::level(g, at.y())))
                            .map_err(pert_ui::ApplicationError::from)?;
                        points.insert(
                            index,
                            Knot {
                                at: time,
                                value,
                                curve: if holds {
                                    AutomationCurve::Step
                                } else {
                                    AutomationCurve::Linear
                                },
                            },
                        );
                        (Handle::Knot(index), true)
                    }
                }
            }
        };
        let (Handle::Knot(index) | Handle::Bend(index)) = handle;
        if !created && let Some(point) = points.get(index) {
            self.curves.point.set(Some((plot.lane.id, point.at)))?;
        }
        cx.capture_pointer()?;
        self.drag = Some(Drag {
            revision: inputs.revision,
            lane: plot.lane.id,
            handle,
            start: at,
            grid: g,
            current: points.clone(),
            origin: points,
            created,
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
                    time = between(&drag.origin, index, wanted, self.snap, self.end);
                }
                // A switch turns over where the pointer passes the middle.
                let slipped = (at.y() - drag.start.y()).abs() < 3.;
                let level = if drag.created || (plot.scale.stepped() && !slipped) {
                    Self::level(g, at.y())
                } else {
                    shape::level(origin) + up
                };
                let value = if up == 0. || (plot.scale.stepped() && slipped) {
                    origin.value
                } else {
                    (plot.scale.value(level)).map_err(pert_ui::ApplicationError::from)?
                };
                if let Some(point) = points.get_mut(index) {
                    point.at = time;
                    point.value = value;
                }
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
        let selected = drag.current.get(index).map(|point| (drag.lane, point.at));
        if !drag.created && drag.current == drag.origin {
            return Ok(());
        }
        if self.write(drag.revision, &drag.current)? {
            self.curves.point.set(selected)?;
        }
        Ok(())
    }

    fn write(&self, revision: ProjectRevision, points: &[Knot]) -> Result<bool, RuntimeError> {
        let Ok(plot) = &self.plot else {
            return Ok(false);
        };
        let op = plot.owner.update(&plot.lane, points);
        self.curves.save(revision, |_| op)
    }

    fn remove(&mut self, index: usize) -> Result<(), RuntimeError> {
        let (Ok(plot), Some(inputs)) = (&self.plot, &self.inputs) else {
            return Ok(());
        };
        let mut points = plot.lane.points.clone();
        if index < points.len() {
            points.remove(index);
            if self.write(inputs.revision, &points)? {
                self.curves.point.set(None)?;
            }
        }
        Ok(())
    }

    pub(super) fn curve_key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.transition == KeyTransition::Released {
            return Ok(InputOutcome::Ignored);
        }
        let key = keyboard.control_key(event);
        if self.drag.is_some() {
            if key == KeyCode::Escape {
                self.cancel_input(cx);
            }
            return Ok(InputOutcome::Handled);
        }
        if self.grid.panning() {
            return self.grid.key(cx, key);
        }
        let modifiers = keyboard.modifiers();
        // The application moves through its views with Alt and the arrows.
        if modifiers.alt {
            return Ok(InputOutcome::Ignored);
        }
        let selected = self.selected;
        match (key, selected) {
            (KeyCode::ArrowLeft | KeyCode::ArrowRight, _) if modifiers.primary() => {
                self.step(key == KeyCode::ArrowRight)?;
            }
            _ if modifiers.primary() => return self.grid.key(cx, key),
            (KeyCode::Escape, Some(_)) => self.curves.point.set(None)?,
            (KeyCode::Delete | KeyCode::Backspace, Some(index)) => self.remove(index)?,
            (
                KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown,
                Some(index),
            ) => self.nudge(index, key, modifiers.shift)?,
            _ => return self.grid.key(cx, key),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    /// Selects the next or the previous point, and brings it into view.
    fn step(&mut self, forward: bool) -> Result<(), RuntimeError> {
        let Ok(plot) = &self.plot else {
            return Ok(());
        };
        let last = plot.lane.points.len().saturating_sub(1);
        let index = match (self.selected, forward) {
            (Some(index), true) => (index + 1).min(last),
            (Some(index), false) => index.saturating_sub(1),
            (None, true) => 0,
            (None, false) => last,
        };
        if let Some(point) = plot.lane.points.get(index) {
            self.curves.point.set(Some((plot.lane.id, point.at)))?;
            self.show(point.at)?;
        }
        Ok(())
    }

    /// Scrolls to a time. The playhead no longer pulls the view back from there.
    fn show(&self, at: TickSpan) -> Result<(), RuntimeError> {
        let before = self.grid.get().map(|g| g.window());
        self.grid.reveal(self.sheet.column(at))?;
        if self.grid.get().map(|g| g.window()) != before {
            self.follow.set(false)?;
        }
        Ok(())
    }

    /// Moves a point by one step of the grid, or its value by a hundredth.
    fn nudge(&mut self, index: usize, key: KeyCode, coarse: bool) -> Result<(), RuntimeError> {
        let (Ok(plot), Some(inputs)) = (&self.plot, &self.inputs) else {
            return Ok(());
        };
        let mut points = plot.lane.points.clone();
        let Some(point) = points.get(index).copied() else {
            return Ok(());
        };
        let mut next = point;
        let ticks = point.at.as_u64();
        let snap = self.snap.as_u64().max(1);
        let wanted = match key {
            KeyCode::ArrowLeft => ticks.saturating_sub(1) / snap * snap,
            KeyCode::ArrowRight => (ticks / snap).saturating_add(1).saturating_mul(snap),
            _ => ticks,
        };
        if wanted != ticks {
            next.at = between(&points, index, TickSpan::new(wanted), self.snap, self.end);
        } else if matches!(key, KeyCode::ArrowUp | KeyCode::ArrowDown) {
            let size = match (plot.scale.stepped(), coarse) {
                (true, _) => 1.,
                (false, true) => 0.1,
                (false, false) => 0.01,
            };
            let sign = if key == KeyCode::ArrowUp { 1. } else { -1. };
            next.value = (plot.scale.value(shape::level(&point) + sign * size))
                .map_err(pert_ui::ApplicationError::from)?;
        }
        if next == point {
            return Ok(());
        }
        let lane = plot.lane.id;
        if let Some(point) = points.get_mut(index) {
            *point = next;
        }
        if self.write(inputs.revision, &points)? {
            self.curves.point.set(Some((lane, next.at)))?;
            self.show(next.at)?;
        }
        Ok(())
    }
}
