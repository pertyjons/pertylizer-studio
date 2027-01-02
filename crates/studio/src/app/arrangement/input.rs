//! Pointer and keyboard gestures on the timeline.
use super::*;
use crate::components::status::Message;

impl Timeline {
    /// The bar and the row at a place in the grid.
    pub(super) fn bar_cell(
        &self,
        g: crate::components::interval::Geometry,
        at: Point,
    ) -> Option<(u64, u32)> {
        let (_, row) = g.cell(at)?;
        Some((self.bars.at(bars::time_at(g, at.x())).index, row))
    }

    pub(super) fn pointer_gesture(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let local = cx.to_local(event.position());
        if let Some(mut drag) = self.drag.take() {
            if let Some(at) = local {
                drag.pointer = at;
                drag.moved |= at.distance(drag.pressed) >= pert_ui::DRAG_THRESHOLD;
            }
            drag.target = local
                .filter(|_| !event.is_outside())
                .and_then(|at| self.bar_cell(drag.grid, at));
            if drag.moved {
                self.clicks.reset();
            }
            if event.kind() == PointerKind::Release(PointerButton::Primary) {
                self.tip.finish(cx);
                cx.release_pointer();
                let known: BTreeSet<_> = {
                    let before = self.owner.borrow().core.snapshot();
                    let placements = &before.document().data().placements;
                    placements.iter().map(Placement::id).collect()
                };
                match self.commit_drag(&drag) {
                    Err(error) => self.message.set(Message::error(error))?,
                    Ok(None) => {
                        self.message
                            .set(self.missing(|clip| self.marked.contains(&clip.id)))?;
                        self.inspector.clip(drag.held)?;
                    }
                    Ok(Some((id, pattern))) => {
                        if self.select_placement(id, Some(pattern), false)? {
                            self.marked = BTreeSet::from([id]);
                            self.inspector.clip(id)?;
                            // Every copy can lack a module, not only the held one.
                            self.message
                                .set(self.missing(|clip| !known.contains(&clip.id)))?;
                        }
                    }
                }
            } else {
                self.preview_drag(cx, drag)?;
            }
            cx.invalidate(Invalidation::Paint);
            return Ok(InputOutcome::Handled);
        }
        if self.section_drag(cx, event)?
            || self.loop_drag(cx, event)?
            || self.change_drag::<MeterChange>(cx, event)?
            || self.change_drag::<TempoChange>(cx, event)?
        {
            return Ok(InputOutcome::Handled);
        }
        if self.grid.navigate(cx, event, &self.follow, |column| {
            if !self.audition.seek_song(time(column))? {
                self.message
                    .set("Start arrangement playback to seek".into())?;
            }
            Ok(())
        })? {
            self.clicks.reset();
            return Ok(InputOutcome::Handled);
        }
        if self.loop_press(cx, event)?
            || self.change_press::<MeterChange>(cx, event)?
            || self.change_press::<TempoChange>(cx, event)?
        {
            return Ok(InputOutcome::Handled);
        }
        if let Some(outcome) = self.section_press(cx, event)? {
            return Ok(outcome);
        }
        if event.kind() == PointerKind::Press(PointerButton::Primary)
            && !event.is_outside()
            && let (Some(at), Some(g)) = (local, self.grid.get())
            && at.x() < LEFT
            && let Some((_, index)) = g.cell(Point::new(LEFT, at.y())?)
            && let Some(row) = self.rows.get(index as usize)
        {
            let mut mix = row.mix.clone();
            let y = g.y(index);
            if RowData::mute(y)?.contains(at) {
                mix.mute = !mix.mute;
            } else if RowData::volume(y, g.height)?.contains(at) {
                mix.volume = perty_project::sampling::UnitValue::try_from(
                    ((at.x() - 12.) / (LEFT - 24.)).clamp(0., 1.),
                )
                .map_err(pert_ui::ApplicationError::new)?;
            } else if at.x() < LEFT - 30. && at.y() < y + 22. {
                self.clicks.reset();
                self.patterns.set(false)?;
                self.marked = row.cells.iter().map(|c| c.placement.id).collect();
                if let Some(first) = row.cells.first() {
                    if !self.choose(
                        Slot {
                            track: row.id,
                            start: first.placement.start,
                        },
                        Some(first),
                    )? {
                        return Ok(InputOutcome::Handled);
                    }
                } else {
                    self.browser.clear_placement()?;
                }
                self.inspector.track(&self.browser, row.id)?;
                cx.invalidate(Invalidation::Paint);
                return Ok(InputOutcome::Handled);
            } else {
                return Ok(InputOutcome::Ignored);
            }
            if self.page.as_ref().map(|p| p.revision)
                == Some(self.owner.borrow().core.snapshot().revision())
            {
                self.inspector.track(&self.browser, row.id)?;
                let op = Op::Track(perty_project::authoring::operations::TrackEdit::SetMix {
                    track: row.id,
                    mix,
                });
                let result = self.owner.borrow_mut().apply(op);
                self.message.set(Message::outcome(result))?;
            }
            return Ok(InputOutcome::Handled);
        }
        if event.kind() == PointerKind::Press(PointerButton::Primary)
            && !event.is_outside()
            && let (Some(at), Some(g)) = (local, self.grid.get())
            && let Some((bar, index)) = self.bar_cell(g, at)
            && let Some(row) = self.rows.get(index as usize)
        {
            self.patterns.set(false)?;
            self.inspector.leave_mark()?;
            let slot = Slot {
                track: row.id,
                start: self.bars.bar(bar).start,
            };
            let clip = row
                .cells
                .iter()
                .rev()
                .find(|c| g.x(c.left()) <= at.x() && at.x() < g.x(c.right()));
            if let Some(c) = clip {
                let id = c.placement.id;
                let mods = cx.modifiers();
                if mods.shift && !mods.primary() {
                    if !self.marked.remove(&id) {
                        if self.choose(slot, clip)? {
                            self.marked.insert(id);
                            self.inspector.clip(id)?;
                        }
                    } else if self.selected.get()? == Some(id) {
                        if let Some(other) = self
                            .rows
                            .iter()
                            .flat_map(|r| &r.cells)
                            .find(|c| self.marked.contains(&c.placement.id))
                        {
                            if self.choose(slot, Some(other))? {
                                self.inspector.clip(other.placement.id)?;
                            } else {
                                self.marked.insert(id);
                            }
                        } else {
                            self.browser.clear_placement()?;
                        }
                    }
                    self.clicks.reset();
                    cx.invalidate(Invalidation::Paint);
                    return Ok(InputOutcome::Handled);
                }
                if !self.choose(slot, clip)? {
                    return Ok(InputOutcome::Handled);
                }
                if !self.marked.contains(&id) {
                    self.marked = BTreeSet::from([id]);
                }
                let copy =
                    mods.primary()
                        .then_some(if mods.shift { Mode::Copy } else { Mode::Link });
                if copy.is_none() && self.clicks.press_event(cx, event) == Some(2) {
                    self.clicks.reset();
                    self.nav.open(Editor::Preview(Workspace::Patterns))(cx)?;
                } else if let Some(page) = &self.page {
                    cx.capture_pointer()?;
                    let resize = (copy.is_none()
                        && g.zone(at, c.left(), c.right())
                            == crate::components::interval::Zone::End)
                        .then_some(id);
                    self.preview_drag(
                        cx,
                        drag::Drag {
                            preview: Vec::new(),
                            pressed: at,
                            pointer: at,
                            moved: false,
                            held: id,
                            anchor: (bar, index),
                            target: Some((bar, index)),
                            grid: g,
                            revision: page.revision,
                            resize,
                            copy,
                        },
                    )?;
                }
            } else {
                self.clicks.reset();
                if self.choose(slot, None)? {
                    self.marked.clear();
                }
            }
            cx.invalidate(Invalidation::Paint);
            return Ok(InputOutcome::Handled);
        }
        Ok(InputOutcome::Ignored)
    }

    pub(super) fn timeline_key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.transition == KeyTransition::Pressed {
            let key = keyboard.control_key(event);
            if self.drag.is_some()
                || self.part_drag.is_some()
                || self.loop_drag.is_some()
                || self.meter.dragging()
                || self.tempo.dragging()
            {
                if key == KeyCode::Escape {
                    self.cancel_input(cx);
                }
                return Ok(InputOutcome::Handled);
            }
            if key == KeyCode::Escape && self.inspector.transform.escape()? {
                return Ok(InputOutcome::Handled);
            }
            if self.part.is_some() && !self.grid.panning() {
                match key {
                    KeyCode::Escape => self.inspector.leave_mark()?,
                    KeyCode::Delete => self.sections.remove()?,
                    KeyCode::Enter => self.sections.go_to()?,
                    KeyCode::F2 => self.sections.rename(cx)?,
                    _ => return self.grid.key(cx, key),
                }
                return Ok(InputOutcome::Handled);
            }
            if let Some(outcome) = self.change_key::<MeterChange>(cx, key)? {
                return Ok(outcome);
            }
            if let Some(outcome) = self.change_key::<TempoChange>(cx, key)? {
                return Ok(outcome);
            }
            if !self.grid.panning() && key == KeyCode::Escape && !self.marked.is_empty() {
                self.marked.clear();
                self.browser.clear_placement()?;
                cx.invalidate(Invalidation::Paint);
                return Ok(InputOutcome::Handled);
            }
            if !self.grid.panning()
                && key == KeyCode::Enter
                && let Some(id) = self.selected.get()?
                && let Some(c) = self
                    .rows
                    .iter()
                    .flat_map(|r| &r.cells)
                    .find(|c| c.placement.id == id)
            {
                if !self.choose(
                    Slot {
                        track: c.placement.track,
                        start: c.placement.start,
                    },
                    Some(c),
                )? {
                    return Ok(InputOutcome::Handled);
                }
                self.nav.open(Editor::Preview(Workspace::Patterns))(cx)?;
                return Ok(InputOutcome::Handled);
            }
            if key == KeyCode::Delete && !self.marked.is_empty() && !self.grid.panning() {
                let Some(g) = self.grid.get() else {
                    return Ok(InputOutcome::Ignored);
                };
                let visible = g
                    .visible_rows()
                    .filter_map(|i| self.rows.get(i as usize))
                    .flat_map(|row| &row.cells)
                    .filter(|c| {
                        self.marked.contains(&c.placement.id)
                            && g.x(c.left()) < LEFT + g.body.width()
                            && g.x(c.right()) > LEFT
                    })
                    .map(|c| Op::Delete(DeleteEntity::Placement(c.placement.id)))
                    .collect::<Vec<_>>();
                if visible.len() != self.marked.len() {
                    self.message
                        .set("Bring all selected clips into view before deleting".into())?;
                } else {
                    let result = self.owner.borrow_mut().apply_all(
                        perty_project::authoring::operations::AtomicEdit::new(visible),
                    );
                    if result.is_ok() {
                        self.marked.clear();
                    }
                    self.message.set(Message::outcome(result))?;
                }
                return Ok(InputOutcome::Handled);
            }
            return self.grid.key(cx, key);
        }
        Ok(InputOutcome::Ignored)
    }
}
