//! Keys on the automation columns.
use super::*;
use crate::app::roll::tracker::entry::digit;
use crate::app::{
    curves::{self, Cell, RowLane},
    shell::workspace::Visit,
};
use crate::components::status::Message;

/// Digits, a sign and a decimal point.
const LONGEST: usize = 8;

impl Roll {
    fn row_lane(&self) -> Option<&RowLane> {
        self.tracker.automation.lanes.get(self.tracker.lane()?)
    }

    /// Puts the cursor in a lane and tells what the lane is.
    pub(super) fn enter_lane(
        &mut self,
        cx: &mut EventContext,
        lane: usize,
    ) -> Result<(), RuntimeError> {
        let t = &mut self.tracker;
        let Some(id) = t.automation.lanes.get(lane).map(|lane| lane.id) else {
            return Ok(());
        };
        if t.automation.cursor != Some(id) {
            t.origin = None;
        }
        t.automation.cursor = Some(id);
        t.automation.stepping = false;
        t.field = 0;
        t.reveal();
        self.cursor_changed()?;
        self.tell_lane()?;
        cx.invalidate(Invalidation::Paint);
        Ok(())
    }

    /// Goes back to the voices. The line no longer tells about the lane.
    pub(super) fn leave_lane(&mut self) -> Result<(), RuntimeError> {
        if self.tracker.automation.cursor.take().is_none() {
            return Ok(());
        }
        self.tracker.automation.told = None;
        self.tracker.digits.clear();
        self.message.set(Message::default())
    }

    pub(super) fn tell_lane(&mut self) -> Result<(), RuntimeError> {
        let Some(lane) = self.row_lane() else {
            return Ok(());
        };
        let t = &self.tracker;
        let row = t.cursor.as_u64() / t.spacing.as_u64();
        let more = match lane.cell(row, t.spacing) {
            Cell::Point(_, after) if after.as_u64() > 0 => {
                format!(" · The point comes {} ticks into the row", after.as_u64())
            }
            _ => String::new(),
        };
        let text = Message::info(format!(
            "{} · {} · Enter opens the curve{more}",
            lane.name,
            lane.help()
        ));
        self.tracker.automation.told = Some(text.clone());
        self.message.set(text)
    }

    pub(super) fn lane_key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        k: &KeyboardState,
        last: usize,
    ) -> Result<Option<InputOutcome>, RuntimeError> {
        use KeyCode::*;
        let done = Some(InputOutcome::Handled);
        let key = k.control_key(event);
        if event.transition == KeyTransition::Released {
            return Ok(Some(InputOutcome::Ignored));
        }
        cx.invalidate(Invalidation::Paint);
        let fresh = event.transition == KeyTransition::Pressed;
        if k.modifiers().primary() {
            let plain = !k.modifiers().shift && !k.modifiers().alt;
            self.tracker.automation.stepping = false;
            match key {
                KeyA | KeyC | KeyV if plain && !fresh => return Ok(done),
                KeyC if plain => self.copy_rows()?,
                KeyV if plain => self.paste_rows()?,
                _ => {
                    if key == KeyA && plain {
                        self.tracker.origin = None;
                        self.leave_lane()?;
                        self.tracker.reveal();
                    }
                    return Ok(None);
                }
            }
            self.tracker.digits.clear();
            return Ok(done);
        }
        if !matches!(key, Equal | Minus) {
            self.tracker.automation.stepping = false;
        }
        if !k.modifiers().alt && self.lane_entry(event.code, fresh)? {
            return Ok(done);
        }
        let t = &mut self.tracker;
        let row = (t.cursor.as_u64() / t.spacing.as_u64()) as usize;
        let previous = (anchor(t.cursor, t.spacing), t.voice);
        let lane = t.lane().unwrap_or(0);
        let next = match key {
            ArrowUp => row.saturating_sub(1),
            ArrowDown => (row + 1).min(last),
            PageUp => row.saturating_sub(t.rows.get()),
            PageDown => (row + t.rows.get()).min(last),
            Home => 0,
            End => last,
            ArrowLeft => {
                if let Some(lane) = lane.checked_sub(1) {
                    self.enter_lane(cx, lane)?;
                }
                return Ok(done);
            }
            ArrowRight if lane + 1 < t.lane_count() => {
                self.enter_lane(cx, lane + 1)?;
                return Ok(done);
            }
            ArrowRight => {
                t.origin = None;
                (t.voice, t.field) = (0, 0);
                self.leave_lane()?;
                self.tracker.reveal();
                self.cursor_changed()?;
                return Ok(done);
            }
            Enter => {
                // Held after a typed value, it does not go on to the panel.
                if fresh {
                    self.open_lane(cx)?;
                }
                return Ok(done);
            }
            Escape => {
                t.origin = None;
                self.tell_lane()?;
                return Ok(done);
            }
            Equal | Minus => {
                t.digits.clear();
                self.tracker.automation.stepping =
                    self.edit_lane(|lane, rows| lane.step(rows, key == Equal))?;
                return Ok(done);
            }
            Delete => {
                t.digits.clear();
                self.edit_lane(RowLane::clear)?;
                return Ok(done);
            }
            _ => return Ok(Some(InputOutcome::Ignored)),
        };
        t.cursor = t.tick(next);
        t.origin = (k.modifiers().shift).then_some(t.origin.unwrap_or(previous));
        self.enter_lane(cx, lane)?;
        Ok(done)
    }

    /// Takes what belongs to a typed value. False for any other key.
    fn lane_entry(&mut self, code: KeyCode, fresh: bool) -> Result<bool, RuntimeError> {
        let Some((signed, stepped)) = self.row_lane().map(|l| (l.signed(), l.stepped())) else {
            return Ok(false);
        };
        let stepping = self.tracker.automation.stepping;
        let typed = &mut self.tracker.digits;
        let sign = match code {
            KeyCode::Period | KeyCode::Comma => Some('.'),
            // The first minus is a sign. Others go down a step, also when held.
            KeyCode::Minus if signed && typed.is_empty() && !stepping => Some('-'),
            code => digit(code),
        };
        if let Some(sign) = sign {
            // A held key types one character.
            if !fresh {
                return Ok(true);
            }
            self.options.follow.set(false)?;
            if stepped {
                self.tracker.digits = sign.to_string();
                self.commit_lane()?;
                self.tracker.digits.clear();
            } else if typed.len() >= LONGEST {
                self.message
                    .set("Value too long. Use Backspace or Escape".into())?;
            } else {
                typed.push(sign);
                self.message.set(Message::default())?;
            }
            return Ok(true);
        }
        if typed.is_empty() {
            return Ok(false);
        }
        match code {
            KeyCode::Enter => self.commit_lane()?,
            KeyCode::Backspace => {
                typed.pop();
                self.tell_lane()?;
            }
            KeyCode::Escape => {
                typed.clear();
                self.tell_lane()?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn commit_lane(&mut self) -> Result<(), RuntimeError> {
        let typed = self.tracker.digits.clone();
        if self.edit_lane(|lane, rows| lane.typed(rows, &typed))? {
            self.tracker.digits.clear();
        }
        Ok(())
    }

    /// Makes one edit of the cursor's lane, and tells why it was refused. False then.
    fn edit_lane(
        &self,
        edit: impl FnOnce(&RowLane, &curves::Rows) -> Result<Option<Op>, crate::document::Error>,
    ) -> Result<bool, RuntimeError> {
        let Some(lane) = self.row_lane() else {
            return Ok(false);
        };
        match edit(lane, &self.tracker.lane_rows()) {
            Ok(op) => {
                self.message.set(Message::default())?;
                self.batch(op.into_iter().collect())?;
            }
            Err(error) => self.message.set(Message::error(error))?,
        }
        Ok(self.message.get()?.is_empty())
    }

    fn copy_rows(&self) -> Result<(), RuntimeError> {
        let Some(lane) = self.row_lane() else {
            return Ok(());
        };
        let rows = self.tracker.lane_rows();
        let count = rows.range.clone().count();
        let copied = lane.copy(&rows);
        self.options.tracker.copied_rows.replace(Some(copied));
        self.message.set(Message::info(format!(
            "Copied {} of {}",
            curves::rows(count),
            lane.name
        )))
    }

    fn paste_rows(&self) -> Result<(), RuntimeError> {
        let Some(lane) = self.row_lane() else {
            return Ok(());
        };
        let Some(copied) = self.options.tracker.copied_rows.borrow().clone() else {
            return self.message.set("Copy rows of a lane first".into());
        };
        let block = self.tracker.origin.is_some();
        match lane.paste(&copied, &self.tracker.lane_rows(), block) {
            Ok((op, count)) => {
                self.message.set(Message::default())?;
                self.batch(op.into_iter().collect())?;
                if self.message.get()?.is_empty() {
                    let text = format!("Pasted {} in {}", curves::rows(count), lane.name);
                    self.message.set(Message::info(text))?;
                }
                Ok(())
            }
            Err(error) => self.message.set(Message::error(error)),
        }
    }

    /// Shows the lane as a curve in Patterns.
    fn open_lane(&self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let (Some(lane), Ok(bar)) = (self.row_lane(), &self.bar) else {
            return Ok(());
        };
        self.panel.lane.set(Some(lane.id))?;
        let (nav, tools) = (self.panel.nav.clone(), self.panel.tools.clone());
        let editor = Editor::Object(Object::Pattern(bar.id));
        cx.defer(move |ui| {
            // The panel is there to open once Patterns is.
            nav.show(ui, editor, Visit::Open)?;
            match tools.expand(curves::KEY) {
                // The status line tells why the view could not be shown.
                Err(RuntimeError::Unmounted) if !nav.status.get()?.is_empty() => Ok(()),
                opened => opened.map(|_| ()),
            }
        })?;
        Ok(())
    }
}
