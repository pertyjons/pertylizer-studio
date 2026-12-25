//! Pointer and keyboard gestures on the note grid.
use super::*;

impl Roll {
    pub(super) fn pointer_gesture(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        if self.inspector.transform.draft.get()?.is_some()
            && matches!(event.kind(), PointerKind::Press(_))
        {
            self.inspector.transform.cancel()?;
            return Ok(InputOutcome::Handled);
        }
        if self.tracker.enabled {
            return self.tracker_pointer(cx, event);
        }
        if self.velocity_input(cx, event)? {
            self.show_tip(cx, cx.to_local(event.position()))?;
            return Ok(InputOutcome::Handled);
        }
        if self.key.is_some() {
            if event.kind() == PointerKind::Release(PointerButton::Primary) {
                self.key = None;
                cx.release_pointer();
                self.audition.pointer_up()?;
                cx.invalidate(Invalidation::Paint);
            }
            return Ok(InputOutcome::Handled);
        }
        if let Some((origin, _, g)) = self.band {
            if Some(g) != self.grid.get() {
                self.cancel_input(cx);
            } else if let Some(at) = cx.to_local(event.position()) {
                self.band = Some((origin, at, g));
                if event.kind() == PointerKind::Release(PointerButton::Primary) {
                    self.band = None;
                    cx.release_pointer();
                    if !event.is_outside()
                        && let Ok(bar) = &self.bar
                    {
                        let area = Rect::from_corners(origin, at)?.intersection(g.body);
                        for (id, tone) in &bar.notes {
                            if note_box(g, *tone, self.high)?.intersects(area) {
                                self.marked.insert(*id);
                            }
                        }
                    }
                }
            }
            self.publish_selection()?;
            cx.invalidate(Invalidation::Paint);
            return Ok(InputOutcome::Handled);
        }
        if self.bar.is_ok()
            && self.drag.is_none()
            && self
                .grid
                .navigate(cx, event, &self.options.follow, |column| {
                    if let Ok(bar) = &self.bar {
                        // Round down to the containing tick. The grid spans at most u32::MAX columns.
                        let tick = ClipTick::new((column * STEP.as_u64() as f64).floor() as u64);
                        if tick.as_u64() < bar.length.as_u64()
                            && !self.audition.seek_loop(bar.id, tick)?
                        {
                            self.message.set("Start this pattern loop to seek".into())?;
                        }
                    }
                    Ok(())
                })?
        {
            return Ok(InputOutcome::Handled);
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|d| Some(d.geometry) != self.grid.get())
        {
            self.cancel_input(cx);
            return Ok(InputOutcome::Handled);
        }
        let local = cx
            .to_local(event.position())
            .filter(|_| !event.is_outside());
        let cell = self
            .grid
            .get()
            .and_then(|g| local.and_then(|p| tone_at(g, p, self.high, self.snap)));
        match event.kind() {
            PointerKind::Press(button @ (PointerButton::Primary | PointerButton::Secondary))
                if self.drag.is_none() =>
            {
                if button == PointerButton::Primary
                    && let (Some(at), Some(g)) = (local, self.grid.get())
                    && at.x() >= 0.
                    && at.x() < LEFT
                    && self.bar.is_ok()
                    && let Some((_, row)) = g.cell(Point::new(LEFT, at.y())?)
                    && let Ok(note) = MidiNote::new(
                        self.high.as_u8()
                            - u8::try_from(row).map_err(pert_ui::ApplicationError::new)?,
                    )
                    && let Some(instrument) = self.target.get()?
                    && self.audition.held().is_none()
                {
                    cx.capture_pointer()?;
                    if self.audition.press(instrument, note)? {
                        self.key = Some(note);
                    } else {
                        cx.release_pointer();
                    }
                    cx.invalidate(Invalidation::Paint);
                    return Ok(InputOutcome::Handled);
                }
                let (Some(point), Some(cell), Some(grid), Ok(bar)) =
                    (local, cell, self.grid.get(), &self.bar)
                else {
                    return Ok(InputOutcome::Ignored);
                };
                if self.selected.get()? != Some(bar.id) {
                    return Ok(InputOutcome::Ignored);
                }
                let original =
                    tone_at(grid, point, self.high, TickSpan::new(1)).and_then(|raw| hit(bar, raw));
                if button == PointerButton::Secondary {
                    if let Some((note, _)) = original {
                        self.apply(Op::Delete(DeleteEntity::Note {
                            pattern: bar.id,
                            note,
                        }))?;
                    }
                    return Ok(InputOutcome::Handled);
                }
                if cx.modifiers().shift {
                    if let Some((id, _)) = original {
                        if !self.marked.remove(&id) {
                            self.marked.insert(id);
                        }
                    } else {
                        cx.capture_pointer()?;
                        self.band = Some((point, point, grid));
                    }
                    self.publish_selection()?;
                    cx.invalidate(Invalidation::Paint);
                    return Ok(InputOutcome::Handled);
                }
                cx.capture_pointer()?;
                self.message.set(String::new())?;
                if !original.is_some_and(|(id, _)| self.marked.contains(&id)) {
                    self.marked = original.map(|(id, _)| id).into_iter().collect();
                }
                self.drag = Some(Drag {
                    revision: self.revision.get()?,
                    pattern: bar.id,
                    original,

                    zone: original.map_or(Zone::Body, |(_, n)| {
                        grid.zone(point, step(n.start), step(n.end()))
                    }),
                    anchor: cell,
                    geometry: grid,
                    preview: Some(original.map_or(cell, |(_, tone)| tone)),
                });
            }
            PointerKind::Move if let Some(drag) = &mut self.drag => {
                drag.preview = cell.and_then(|c| drag.proposed(c));
            }
            PointerKind::Release(PointerButton::Primary)
                if let Some(mut drag) = self.drag.take() =>
            {
                cx.release_pointer();
                drag.preview = cell.and_then(|c| drag.proposed(c));
                self.tip.finish(cx);
                self.submit(&drag)?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        self.show_tip(cx, local)?;
        self.publish_selection()?;
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    pub(super) fn grid_key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if self.tracker.enabled
            && self.inspector.transform.draft.get()?.is_none()
            && let Some(result) = self.tracker_key(cx, event, keyboard)?
        {
            return Ok(result);
        }
        if event.transition != KeyTransition::Pressed {
            return Ok(InputOutcome::Ignored);
        }
        let key = keyboard.control_key(event);
        if self.inspector.transform.draft.get()?.is_some() {
            if key == KeyCode::Escape {
                self.inspector.transform.cancel()?;
                return Ok(InputOutcome::Handled);
            }
            // Let workspace shortcuts such as Undo reach the command router.
            return Ok(InputOutcome::Ignored);
        }
        if self.level.is_some() || self.drag.is_some() || self.band.is_some() || self.key.is_some()
        {
            if key == KeyCode::Escape {
                self.cancel_input(cx);
            }
            return Ok(InputOutcome::Handled);
        }
        if self.bar.is_err() {
            return Ok(InputOutcome::Ignored);
        }
        let Some(bar) = self.bar.as_ref().ok().filter(|_| !self.grid.panning()) else {
            return self.grid.key(cx, key);
        };
        if key == KeyCode::KeyA && keyboard.modifiers().primary() {
            self.marked = bar.notes.iter().map(|(id, _)| *id).collect();
        } else if !self.marked.is_empty() && self.selected.get()? == Some(bar.id) {
            let ticks =
                i64::try_from(self.snap.as_u64()).map_err(pert_ui::ApplicationError::new)?;
            match key {
                KeyCode::Delete => {
                    self.batch(
                        self.marked
                            .iter()
                            .map(|note| {
                                Op::Delete(DeleteEntity::Note {
                                    pattern: bar.id,
                                    note: *note,
                                })
                            })
                            .collect(),
                    )?;
                    if self.message.get()?.is_empty() {
                        self.marked.clear();
                    }
                }
                KeyCode::ArrowLeft => self.translate(bar, -ticks, 0)?,
                KeyCode::ArrowRight => self.translate(bar, ticks, 0)?,
                KeyCode::ArrowUp => self.translate(bar, 0, 1)?,
                KeyCode::ArrowDown => self.translate(bar, 0, -1)?,
                KeyCode::Escape => self.marked.clear(),
                _ => return self.grid.key(cx, key),
            }
        } else {
            return self.grid.key(cx, key);
        }
        self.publish_selection()?;
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
}
