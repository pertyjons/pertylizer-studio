//! Keyboard gestures on the curve, and the edits of the selected points.
use super::*;
use crate::app::curves::{
    clipboard::{Copied, count},
    lane::{between, shifted, snapped, without},
};

impl Editor {
    /// Saves other points for the lane. The same points are no edit.
    pub(super) fn write(
        &self,
        revision: ProjectRevision,
        points: &[Knot],
    ) -> Result<bool, RuntimeError> {
        let Ok(plot) = &self.plot else {
            return Ok(false);
        };
        if plot.lane.points == points {
            return Ok(true);
        }
        let op = plot.owner.update(&plot.lane, points);
        self.curves.save(revision, |_| op)
    }

    /// Selects the points of `group` and no others.
    pub(super) fn pick(&self, group: &Group) -> Result<(), RuntimeError> {
        let Ok(plot) = &self.plot else {
            return Ok(());
        };
        let picked = Picked::group(plot.lane.id, &plot.lane.points, group);
        self.curves.picked.set(picked)
    }

    /// Removes the points of `group`. Others stay selected.
    pub(super) fn remove(&mut self, group: &Group) -> Result<(), RuntimeError> {
        let (Ok(plot), Some(inputs)) = (&self.plot, &self.inputs) else {
            return Ok(());
        };
        if self.write(inputs.revision, &without(&plot.lane.points, group))? {
            self.pick(&(&self.selected - group))?;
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
        if self.drag.is_some() || self.band.is_some() {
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
        let plain = modifiers.primary() && !modifiers.shift;
        match key {
            KeyCode::ArrowLeft | KeyCode::ArrowRight if modifiers.primary() => {
                self.step(key == KeyCode::ArrowRight)?;
            }
            KeyCode::KeyA if plain => self.pick(&(0..self.points().len()).collect())?,
            KeyCode::KeyC if plain => self.copy()?,
            KeyCode::KeyV if plain => self.paste()?,
            _ if modifiers.primary() || self.selected.is_empty() => return self.grid.key(cx, key),
            KeyCode::Escape => self.curves.picked.set(Picked::default())?,
            KeyCode::Delete | KeyCode::Backspace => self.remove(&self.selected.clone())?,
            KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown => {
                self.nudge(key, modifiers.shift)?;
            }
            _ => return self.grid.key(cx, key),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    /// Selects the point after the selected ones or before them, and brings it into view.
    fn step(&mut self, forward: bool) -> Result<(), RuntimeError> {
        let Ok(plot) = &self.plot else {
            return Ok(());
        };
        let last = plot.lane.points.len().saturating_sub(1);
        let index = if forward {
            (self.selected.last()).map_or(0, |index| (index + 1).min(last))
        } else {
            (self.selected.first()).map_or(last, |index| index.saturating_sub(1))
        };
        if let Some(point) = plot.lane.points.get(index) {
            self.pick(&Group::from([index]))?;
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

    /// Moves the selected points by one step of the grid, or their values by a hundredth.
    /// The first of them goes to the step, and the others as far.
    fn nudge(&mut self, key: KeyCode, coarse: bool) -> Result<(), RuntimeError> {
        let (Ok(plot), Some(inputs)) = (&self.plot, &self.inputs) else {
            return Ok(());
        };
        let points = &plot.lane.points;
        let Some((index, point)) =
            (self.selected.first()).and_then(|index| Some((*index, points.get(*index)?)))
        else {
            return Ok(());
        };
        let ticks = point.at.as_u64();
        let snap = self.snap.as_u64().max(1);
        let size = match (plot.scale.stepped(), coarse) {
            (true, _) => 1.,
            (false, true) => 0.1,
            (false, false) => 0.01,
        };
        let (wanted, level) = match key {
            KeyCode::ArrowLeft => (ticks.saturating_sub(1) / snap * snap, None),
            KeyCode::ArrowRight => ((ticks / snap).saturating_add(1).saturating_mul(snap), None),
            KeyCode::ArrowUp => (ticks, Some(shape::level(point) + size)),
            _ => (ticks, Some(shape::level(point) - size)),
        };
        let at = if wanted == ticks {
            point.at
        } else {
            let wanted = TickSpan::new(wanted);
            between(points, &self.selected, index, wanted, self.snap, self.end)
        };
        let moved = shifted(points, &self.selected, index, at, level, plot.scale)
            .map_err(pert_ui::ApplicationError::from)?;
        if moved != *points && self.write(inputs.revision, &moved)? {
            let picked = Picked::group(plot.lane.id, &moved, &self.selected);
            self.curves.picked.set(picked)?;
            self.show(at)?;
        }
        Ok(())
    }

    fn copy(&self) -> Result<(), RuntimeError> {
        let Ok(plot) = &self.plot else {
            return Ok(());
        };
        let points: Vec<_> = (self.selected.iter())
            .filter_map(|index| plot.lane.points.get(*index).copied())
            .collect();
        if points.is_empty() {
            return self.curves.message.set("Select points to copy".into());
        }
        let copied = Copied::new(&points, plot.scale.stepped());
        self.curves.copied.set(Some(copied))?;
        let text = format!("Copied {}", count(&points));
        self.curves.message.set(Message::info(text))
    }

    /// Puts the copied points at the pointer, in place of those that lie in their interval.
    fn paste(&self) -> Result<(), RuntimeError> {
        let (Ok(plot), Some(inputs), Some(g)) = (&self.plot, &self.inputs, self.grid.get()) else {
            return Ok(());
        };
        let message = &self.curves.message;
        let Some(copied) = self.curves.copied.get()? else {
            return message.set("Copy points first".into());
        };
        let Some(at) = self.pointer.filter(|at| g.body.contains(*at)) else {
            return message.set("Point at the curve where the points should go".into());
        };
        let ticks = g.column(at.x()) * self.sheet.unit.as_u64() as f64;
        let copied = copied.starting(snapped(ticks, self.snap).min(self.end));
        let end = matches!(plot.owner, Owner::Pattern(_)).then_some(self.end);
        let new = match copied.fit(plot.scale.stepped(), end) {
            Ok(new) => new,
            Err(error) => return message.set(Message::error(error)),
        };
        let (Some(first), Some(last)) = (new.first(), new.last()) else {
            return Ok(());
        };
        let covered = first.at..=last.at;
        let mut points = plot.lane.points.clone();
        points.retain(|point| !covered.contains(&point.at));
        points.extend(new);
        points.sort_by_key(|point| point.at);
        if self.write(inputs.revision, &points)? {
            let times = new.iter().map(|point| point.at);
            (self.curves.picked).set(Picked::new(plot.lane.id, times))?;
            message.set(Message::info(format!("Pasted {}", count(new))))?;
        }
        Ok(())
    }
}
