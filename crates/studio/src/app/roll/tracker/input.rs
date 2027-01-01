//! Tracker-specific step entry and recording. See `keyboard/input.rs` for
//! the shared key layout and audition gestures used by Samples and Tracker.
mod copy;
mod entry;
mod lanes;
mod pointer;
use super::commands::Code;
use super::entry::Entry;
use super::*;
use properties::NoteValue;
use std::rc::Rc;

pub(in crate::app::roll) struct Chord {
    tones: Vec<Tone>,
    /// The voice of the cursor when the first key went down.
    voice: usize,
    record: bool,
    pattern: PatternId,
    revision: ProjectRevision,
    token: Rc<()>,
}
impl Chord {
    /// The names of every pitch the chord has collected, for inspection.
    pub(super) fn pitches(&self) -> impl Iterator<Item = pert_ui::InspectValue> + '_ {
        let names = self.tones.iter().map(|tone| note_name(tone.pitch));
        names.map(pert_ui::InspectValue::Text)
    }
}
impl Roll {
    fn chord(&mut self, pitch: MidiNote, event: KeyEvent) -> Result<(), RuntimeError> {
        let Ok(bar) = &self.bar else {
            return Ok(());
        };
        let settings = &self.options.tracker;
        if event.transition == KeyTransition::Repeated {
            return Ok(());
        }
        if event.transition == KeyTransition::Pressed {
            // While a take is recorded, keys go to the take and not into the pattern.
            let record = settings.record.get()? && !self.audition.taking();
            let tone = Tone {
                pitch,
                start: self.tracker.cursor,
                length: settings.length.get()?,
                velocity: settings.velocity.get()?.0,
            };
            let pending = self.tracker.pending.get_or_insert_with(|| Chord {
                tones: vec![],
                voice: self.tracker.voice,
                record,
                pattern: bar.id,
                revision: bar.source.revision(),
                token: self.audition.stop_token(),
            });
            if !pending.tones.iter().any(|n| n.pitch == pitch) {
                pending.tones.push(tone);
            }
            return self.keys.press(
                &self.audition,
                &self.target,
                &self.message,
                event.code,
                pitch,
                Some(tone.velocity),
            );
        }
        if !self.keys.release(&self.audition, event.code)? {
            return Ok(());
        }
        let Some(chord) = self.tracker.pending.take() else {
            return Ok(());
        };
        if chord.record && Rc::ptr_eq(&chord.token, &self.audition.stop_token()) {
            let end = bar.length.as_u64();
            self.insert(
                &chord.tones,
                chord.pattern,
                chord.revision,
                Some(chord.voice),
            )?;
            if self.message.get()?.is_empty() {
                self.publish_selection()?;
                let t = &mut self.tracker;
                let next = (t.cursor.as_u64() + self.options.tracker.advance.get()?.as_u64()) % end;
                t.cursor = ClipTick::new(next);
                t.reveal();
            }
        }
        Ok(())
    }

    /// The notes that an edit changes: all that are marked, wherever that was done.
    fn edited(&self) -> BTreeSet<NoteId> {
        if self.marked.is_empty() {
            self.tracker.range_ids()
        } else {
            self.marked.clone()
        }
    }

    fn cursor_changed(&mut self) -> Result<(), RuntimeError> {
        self.tracker.digits.clear();
        self.options.follow.set(false)?;
        if self.tracker.compact_voice(self.tracker.voice) {
            self.tracker.field = 0;
        }
        self.marked = self.tracker.range_ids();
        self.publish_selection()
    }
    fn move_voice(&self, forward: bool) -> Result<(), RuntimeError> {
        let Some(note) = self.tracker.current() else {
            return Ok(());
        };
        let Ok(bar) = &self.bar else {
            return Ok(());
        };
        self.write(voices::moved(bar, self.tracker.spacing, note, forward))
    }

    pub(in crate::app::roll) fn tracker_tab(
        &mut self,
        cx: &mut EventContext,
        direction: pert_ui::FocusDirection,
    ) -> Result<InputOutcome, RuntimeError> {
        let t = &mut self.tracker;
        if t.pending.is_some() {
            return Ok(InputOutcome::Handled);
        }
        let mut occupied = t
            .lanes
            .columns
            .iter()
            .enumerate()
            .filter_map(|(voice, notes)| (!notes.is_empty()).then_some(voice));
        let next = match direction {
            pert_ui::FocusDirection::Backward => occupied.rfind(|&v| v < t.voice),
            // The voices come after the lanes.
            pert_ui::FocusDirection::Forward if t.lane().is_some() => occupied.next(),
            pert_ui::FocusDirection::Forward => occupied.find(|&v| v > t.voice),
        };
        let next =
            next.filter(|_| t.lane().is_none() || direction == pert_ui::FocusDirection::Forward);
        let Some(next) = next else {
            return Ok(InputOutcome::Ignored);
        };
        t.origin = None;
        t.voice = next;
        self.leave_lane()?;
        self.tracker.reveal();
        self.cursor_changed()?;
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    pub(in crate::app::roll) fn tracker_key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        k: &KeyboardState,
    ) -> Result<Option<InputOutcome>, RuntimeError> {
        use KeyCode::*;
        let done = Some(InputOutcome::Handled);
        if self.tracker.pulling() {
            if k.control_key(event) == Escape {
                self.cancel_input(cx);
            }
            return Ok(done);
        }
        let Ok(bar) = &self.bar else {
            return Ok(Some(InputOutcome::Ignored));
        };
        if self.selected.get()? != Some(bar.id)
            || self.owner.borrow().core.snapshot().revision() != bar.source.revision()
        {
            self.cancel_input(cx);
            self.message.set("Pattern changed. Try again".into())?;
            return Ok(done);
        }
        let last = self.tracker.count(bar) - 1;
        if self.tracker.lane().is_some() && self.tracker.pending.is_none() {
            return self.lane_key(cx, event, k, last);
        }
        if self.tracker.field != 0
            && self.tracker.pending.is_none()
            && !k.modifiers().primary()
            && !k.modifiers().alt
            && if self.tracker.field == COMMAND {
                self.command_key(event, k.control_key(event))?
            } else {
                self.numeric_key(event)?
            }
        {
            cx.invalidate(Invalidation::Paint);
            return Ok(done);
        }
        if k.modifiers().primary()
            && !k.modifiers().shift
            && !k.modifiers().alt
            && self.tracker.pending.is_none()
            && event.transition == KeyTransition::Pressed
        {
            match k.control_key(event) {
                KeyC => self.copy_column()?,
                KeyV => self.paste_column()?,
                key => {
                    if key == KeyA {
                        self.tracker.origin = None;
                    }
                    return Ok(None);
                }
            }
            self.tracker.digits.clear();
            cx.invalidate(Invalidation::Paint);
            return Ok(done);
        }
        if self.tracker.field == 0
            && let Some(pitch) =
                crate::app::keyboard::pitch(event, k, self.options.tracker.octave.get()?)
        {
            self.chord(pitch, event)?;
            cx.invalidate(Invalidation::Paint);
            return Ok(done);
        }
        if event.transition == KeyTransition::Released {
            return Ok(Some(InputOutcome::Ignored));
        }
        let key = k.control_key(event);
        if key == Escape {
            self.cancel_input(cx);
            self.marked.clear();
            self.publish_selection()?;
            return Ok(done);
        }
        if self.tracker.pending.is_some() {
            return Ok(done);
        }
        if k.modifiers().primary() {
            return Ok(None);
        }
        let codes = Entry::codes(self);
        let t = &mut self.tracker;
        // Left and right go through the commands of the note before they leave the column.
        if t.field == COMMAND
            && !k.modifiers().shift
            && matches!(key, ArrowLeft | ArrowRight)
            && commands::turn(&mut t.chosen, &codes, key == ArrowRight)
        {
            t.digits.clear();
            cx.invalidate(Invalidation::Paint);
            return Ok(done);
        }
        let row = (t.cursor.as_u64() / t.spacing.as_u64()) as usize;

        let max = t.max_voice();
        let previous = (anchor(t.cursor, t.spacing), t.voice);
        let fields = if t.compact_voice(t.voice) { 1 } else { FIELDS };
        match key {
            ArrowUp => t.cursor = t.tick(row.saturating_sub(1)),
            ArrowDown => t.cursor = t.tick((row + 1).min(last)),
            PageUp => t.cursor = t.tick(row.saturating_sub(t.rows.get())),
            PageDown => t.cursor = t.tick((row + t.rows.get()).min(last)),
            Home => t.cursor = t.tick(0),
            End => t.cursor = t.tick(last),
            ArrowLeft if t.field > 0 => t.field -= 1,
            ArrowRight if t.field + 1 < fields => t.field += 1,
            ArrowLeft if t.voice > 0 => {
                t.voice -= 1;
                t.field = if t.compact_voice(t.voice) { 0 } else { COMMAND };
            }
            ArrowLeft if t.lane_count() > 0 => {
                let lane = t.lane_count() - 1;
                self.enter_lane(cx, lane)?;
                return Ok(done);
            }
            ArrowRight if t.voice < max => {
                t.voice += 1;
                t.field = 0;
            }
            // Cycle every attack on this row, including voices outside the viewport.
            Backslash => {
                let mut hits = t
                    .lanes
                    .attacks
                    .get(&previous.0)
                    .into_iter()
                    .flatten()
                    .copied();
                if let Some(first) = hits.next() {
                    t.voice = if first > t.voice {
                        first
                    } else {
                        hits.find(|v| *v > t.voice).unwrap_or(first)
                    };
                }
            }
            Enter => {
                let page = (t.field == COMMAND)
                    .then(|| t.command(&codes).map_or("expression", Code::page));
                self.cursor_changed()?;
                if let Some(page) = page {
                    if self.marked.is_empty() {
                        self.message
                            .set("Select a note to see how it is played".into())?;
                    } else if !self.inspector.page(page)? {
                        self.message
                            .set("The Inspector is pinned to something else".into())?;
                    }
                } else {
                    self.options.inspect.set(true)?;
                }
                return Ok(done);
            }
            BracketLeft | BracketRight => {
                self.tracker.digits.clear();
                cx.invalidate(Invalidation::Paint);
                self.move_voice(key == BracketRight)?;
                return Ok(done);
            }
            Equal | Minus | Delete if key != Delete || t.field > 0 => {
                t.digits.clear();
                cx.invalidate(Invalidation::Paint);
                if t.field == COMMAND {
                    let step = if key == Minus { -1. } else { 1. };
                    self.change_command((key != Delete).then_some(step))?;
                } else {
                    self.change_field(if key == Minus { -1 } else { 1 }, key == Delete)?;
                }
                return Ok(done);
            }
            Delete if !self.edited().is_empty() => {
                // All that are marked, as for other edits. The caller deletes them.
                self.tracker.digits.clear();
                self.marked = self.edited();
                self.publish_selection()?;
                return Ok(None);
            }
            _ => return Ok(Some(InputOutcome::Ignored)),
        }
        t.origin =
            (k.modifiers().shift && key != Backslash).then_some(t.origin.unwrap_or(previous));
        t.reveal();
        self.cursor_changed()?;
        cx.invalidate(Invalidation::Paint);
        Ok(done)
    }
}
