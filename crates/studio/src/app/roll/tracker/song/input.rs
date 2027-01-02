//! Keys and pointer over the song.
use super::*;
use crate::app::objects::Object;
use crate::components::status::Message;
use entry::Entry;

impl SongTracker {
    /// Moves the cursor to a row and a column that the plan has.
    fn go(
        &mut self,
        (row, slot, field): (usize, usize, usize),
        extend: bool,
    ) -> Result<(), RuntimeError> {
        self.origin = extend.then(|| self.origin.unwrap_or((self.cursor, self.place)));
        self.digits.clear();
        if let Some(plan) = &self.plan {
            self.cursor = plan.tick(row.min(plan.count() - 1));
            self.place = (plan.slots.get(slot)).and_then(|slot| Self::place_of(plan, *slot));
            self.field = field;
        }
        self.reveal();
        self.follow.set(false)?;
        self.mark();
        self.publish()?;
        if self.too_large() {
            return self.message.set(select::LARGE.into());
        }
        self.tell()
    }

    /// Says which clip the cursor is in, and what is wrong with it.
    pub(super) fn tell(&self) -> Result<(), RuntimeError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        let text = match self.clip(plan) {
            None => Message::info("There is no clip here"),
            Some(clip) if let Some(problem) = plan.problem(clip) => Message::warning(format!(
                "The notes of {} cannot be shown. {problem}",
                clip.label
            )),
            Some(clip) if self.is_armed(clip.id)? => {
                let same = |other: &&Clip| other.pattern == clip.pattern;
                let clips = plan.groups.iter().flat_map(|group| &group.clips);
                match clips.filter(same).count() {
                    0 | 1 => Message::info(format!("{} · Selected clip", clip.label)),
                    many => Message::info(format!(
                        "{} · Selected clip · {many} clips share it",
                        clip.label
                    )),
                }
            }
            Some(clip) => Message::info(format!("{} · Enter selects the clip", clip.label)),
        };
        self.message.set(text)
    }

    /// Makes the clip at the cursor the one that the arrangement has selected.
    fn choose(&self) -> Result<(), RuntimeError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        let Some(clip) = self.clip(plan) else {
            return self.message.set(Message::info("There is no clip here"));
        };
        let objects = &self.nav.objects;
        if objects.select(Object::Placement(clip.id))?.is_none()
            || objects.select(Object::Pattern(clip.pattern))?.is_none()
        {
            return self.message.set("Clip removed".into());
        }
        self.inspector.clip(clip.id)?;
        self.inspector.clips.set(BTreeSet::from([clip.id]))?;
        // The timeline does not go on to the clip that plays.
        self.inspector.follow_clips.set(false)?;
        // The arrangement cannot play before this is put right.
        let snapshot = self.owner.borrow().core.snapshot();
        let missing = crate::app::curves::bindings::missing(&snapshot, |c| c.id == clip.id);
        if missing.is_empty() {
            self.tell()
        } else {
            self.message.set(Message::warning(missing))
        }
    }

    pub(super) fn tab(
        &mut self,
        cx: &mut EventContext,
        direction: pert_ui::FocusDirection,
    ) -> Result<InputOutcome, RuntimeError> {
        let Some(plan) = &self.plan else {
            return Ok(InputOutcome::Ignored);
        };
        if self.held.is_some() {
            return Ok(InputOutcome::Handled);
        }
        if self.inspector.transform.draft.get()?.is_some() {
            return Ok(InputOutcome::Ignored);
        }
        let here = self.slot(plan);
        let heads = |slot: &usize| matches!(plan.slots.get(*slot), Some(Slot::Clips(_)));
        // To the next column with clips, or out of the editor after the last.
        let next = match direction {
            pert_ui::FocusDirection::Forward => (here + 1..plan.slots.len()).find(heads),
            pert_ui::FocusDirection::Backward => (0..here).rev().find(heads),
        };
        let Some(next) = next else {
            return Ok(InputOutcome::Ignored);
        };
        let row = plan.row(self.cursor);
        self.go((row, next, 0), false)?;
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    pub(super) fn key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        k: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        use KeyCode::*;
        let Some(plan) = self.plan.as_ref().filter(|plan| !plan.slots.is_empty()) else {
            return Ok(InputOutcome::Ignored);
        };
        if self.curves.drag.is_some() {
            if k.control_key(event) == Escape {
                self.cancel_input(cx);
            }
            return Ok(InputOutcome::Handled);
        }
        if self.grab.is_some() && k.control_key(event) == Escape {
            self.cancel_input(cx);
            return Ok(InputOutcome::Handled);
        }
        if self.inspector.transform.draft.get()?.is_some() {
            // Other keys, such as Undo, go to the workspace. Notes wait for the preview.
            let escape = k.control_key(event) == Escape;
            if escape && event.transition == KeyTransition::Pressed {
                self.inspector.transform.cancel()?;
                return Ok(InputOutcome::Handled);
            }
            return Ok(InputOutcome::Ignored);
        }
        let voice = matches!(plan.slots.get(self.slot(plan)), Some(Slot::Voice(..)));
        if let Some(outcome) = self.note_key(cx, event, k, voice)? {
            return Ok(outcome);
        }
        let Some(plan) = &self.plan else {
            return Ok(InputOutcome::Ignored);
        };
        let (row, slot, field) = (plan.row(self.cursor), self.slot(plan), self.field);
        let last = |slot: usize| {
            plan.slots
                .get(slot)
                .map_or(0, |slot| self.fields(*slot) - 1)
        };
        let page = self.rows();
        let (row, slot, field) = match k.control_key(event) {
            ArrowUp => (row.saturating_sub(1), slot, field),
            ArrowDown => (row + 1, slot, field),
            PageUp => (row.saturating_sub(page), slot, field),
            PageDown => (row + page, slot, field),
            Home => (0, slot, field),
            End => (plan.count(), slot, field),
            ArrowLeft if field > 0 => (row, slot, field - 1),
            ArrowLeft if slot > 0 => (row, slot - 1, last(slot - 1)),
            ArrowRight if field < last(slot) => (row, slot, field + 1),
            ArrowRight if slot + 1 < plan.slots.len() => (row, slot + 1, 0),
            ArrowLeft | ArrowRight => (row, slot, field),
            Enter => {
                if event.transition == KeyTransition::Pressed {
                    self.choose()?;
                }
                return Ok(InputOutcome::Handled);
            }
            _ => return Ok(InputOutcome::Ignored),
        };
        self.go((row, slot, field), k.modifiers().shift)?;
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    /// Keys that play, write or change notes. None for those that move the cursor.
    fn note_key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        k: &KeyboardState,
        voice: bool,
    ) -> Result<Option<InputOutcome>, RuntimeError> {
        use KeyCode::*;
        let done = Ok(Some(InputOutcome::Handled));
        let key = k.control_key(event);
        let pressed = event.transition == KeyTransition::Pressed;
        let bare = !k.modifiers().primary() && !k.modifiers().alt;
        cx.invalidate(Invalidation::Paint);
        if voice && self.field != 0 && self.held.is_none() && bare {
            let hex = matches!(event.code, KeyA | KeyB | KeyC | KeyD | KeyE | KeyF);
            let typing = entry::digit(event.code).is_some()
                || if self.field == COMMAND {
                    commands::Code::typed(key).is_some()
                } else {
                    hex
                };
            if self.foreign && typing {
                if pressed {
                    self.message.set(select::ELSEWHERE.into())?;
                }
                return done;
            }
            let taken = if self.field == COMMAND {
                self.command_key(event, key)?
            } else {
                self.numeric_key(event)?
            };
            if taken {
                return done;
            }
        }
        if (self.field == 0 || self.held.is_some())
            && let Some(pitch) = crate::app::keyboard::pitch(event, k, self.settings.octave.get()?)
        {
            self.chord(pitch, event)?;
            return done;
        }
        if matches!(
            event.transition,
            KeyTransition::Released | KeyTransition::UnmatchedRelease
        ) {
            return Ok(Some(InputOutcome::Ignored));
        }
        if key == Escape {
            self.release_keys();
            self.digits.clear();
            self.origin = None;
            self.mark();
            self.publish()?;
            self.tell()?;
            return done;
        }
        if self.held.is_some() {
            return done;
        }
        if !bare {
            let plain = k.modifiers().primary() && !k.modifiers().shift && !k.modifiers().alt;
            return match key {
                KeyC | KeyV if plain && voice => {
                    self.digits.clear();
                    match (pressed, key) {
                        (true, KeyC) => self.copy_column()?,
                        (true, _) => self.paste_column()?,
                        (false, _) => {}
                    }
                    done
                }
                _ => Ok(Some(InputOutcome::Ignored)),
            };
        }
        if !voice {
            return Ok(None);
        }
        let codes = Entry::codes(self);
        // Left and right go through the commands of the note before they leave the column.
        if self.field == COMMAND
            && !k.modifiers().shift
            && matches!(key, ArrowLeft | ArrowRight)
            && commands::turn(&mut self.chosen, &codes, key == ArrowRight)
        {
            self.digits.clear();
            return done;
        }
        match key {
            BracketLeft | BracketRight => {
                self.digits.clear();
                self.move_voice(key == BracketRight)?;
            }
            Delete if self.field == 0 => self.delete()?,
            Equal | Minus | Delete => {
                self.digits.clear();
                if self.field == COMMAND {
                    let step = if key == Minus { -1. } else { 1. };
                    self.change_command((key != Delete).then_some(step))?;
                } else {
                    self.change_field(if key == Minus { -1 } else { 1 }, key == Delete)?;
                }
            }
            _ => return Ok(None),
        }
        done
    }

    pub(super) fn pointer(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let plan = self.plan.as_ref().filter(|plan| !plan.slots.is_empty());
        let (Some(at), Some(_)) = (cx.to_local(event.position()), plan) else {
            if self.grab.is_some() || self.curves.drag.is_some() {
                self.cancel_input(cx);
            }
            return Ok(InputOutcome::Ignored);
        };
        if self.held.is_some() {
            return Ok(InputOutcome::Handled);
        }
        if self.inspector.transform.draft.get()?.is_some()
            && matches!(event.kind(), PointerKind::Press(_))
        {
            self.inspector.transform.cancel()?;
            return Ok(InputOutcome::Handled);
        }
        if self.grab.is_none() && self.curve_pointer(cx, event, at)? {
            return Ok(InputOutcome::Handled);
        }
        let Some(plan) = &self.plan else {
            return Ok(InputOutcome::Ignored);
        };
        let bar = self.scrollbar(plan)?;
        let pressed = event.kind() == PointerKind::Press(PointerButton::Primary);
        if self.grab.is_none()
            && pressed
            && let Some(bar) = bar.filter(|bar| bar.track().contains(at))
        {
            self.grab = Some((bar.grab(at), self.top(plan)));
            self.follow.set(false)?;
            cx.capture_pointer()?;
        }
        if let Some((grab, _)) = self.grab {
            if !event.is_refresh()
                && let Some(offset) = bar.and_then(|bar| bar.offset_for_pointer(at, grab))
            {
                self.first = (offset / f64::from(ROW)).round() as usize;
            }
            if event.kind() == PointerKind::Release(PointerButton::Primary) {
                self.grab = None;
                cx.release_pointer();
            }
            cx.invalidate(Invalidation::Paint);
            return Ok(InputOutcome::Handled);
        }
        match event.kind() {
            PointerKind::Scroll(delta) => {
                let step = |delta: f32, distance: isize| match delta {
                    d if d < 0. => -distance,
                    d if d > 0. => distance,
                    _ => 0,
                };
                let shift = cx.modifiers().shift;
                if shift || delta.x().abs() > delta.y().abs() {
                    // Some systems have already turned Shift+wheel sideways.
                    let dx = if shift && delta.y() != 0. {
                        delta.y()
                    } else {
                        delta.x()
                    };
                    self.left = self.leftmost(plan).saturating_add_signed(step(dx, 1));
                    self.left = self.leftmost(plan);
                } else {
                    self.first = self.top(plan).saturating_add_signed(step(delta.y(), 3));
                    self.first = self.top(plan);
                }
                self.follow.set(false)?;
            }
            PointerKind::Press(PointerButton::Primary) => {
                let hit = (self.slots(plan))
                    .find(|(_, slot, x)| at.x() >= *x && at.x() < x + self.width(*slot));
                let row = self.top(plan) + (at.y() / ROW) as usize;
                let row = row.checked_sub(HEADS).filter(|_| at.y() >= TOP);
                let row = row.filter(|row| self.shown(plan).contains(row));
                let (Some(row), true) = (row, hit.is_some() || at.x() < GUTTER) else {
                    return Ok(InputOutcome::Handled);
                };
                let (slot, field) = match hit {
                    Some((index, slot, x)) => {
                        let inside = |field: &usize| self.field_box(slot, *field).0 <= at.x() - x;
                        let field = (1..self.fields(slot)).take_while(inside).count();
                        (index, field)
                    }
                    None => (self.slot(plan), self.field),
                };
                self.go((row, slot, field), cx.modifiers().shift)?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
}
