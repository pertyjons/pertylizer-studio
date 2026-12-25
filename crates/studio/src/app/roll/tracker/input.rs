mod numeric;
mod pointer;
use super::*;
use perty_project::authoring::operations::EditorEdit;
use properties::NoteValue;
use std::rc::Rc;

pub(in crate::app::roll) struct Chord {
    held: BTreeSet<MidiNote>,
    tones: Vec<Tone>,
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
fn semitone(key: KeyCode) -> Option<u8> {
    use KeyCode::*;
    [
        KeyZ, KeyS, KeyX, KeyD, KeyC, KeyV, KeyG, KeyB, KeyH, KeyN, KeyJ, KeyM, Comma, KeyL, Period,
    ]
    .iter()
    .position(|k| *k == key)
    .and_then(|i| u8::try_from(i).ok())
}

impl Roll {
    fn chord(&mut self, step: u8, event: KeyEvent) -> Result<(), RuntimeError> {
        let Ok(bar) = &self.bar else {
            return Ok(());
        };
        let settings = &self.options.tracker;
        let pitch = MidiNote::new(settings.octave.get()?.as_u8() + step)
            .map_err(pert_ui::ApplicationError::new)?;
        if event.transition == KeyTransition::Repeated {
            return Ok(());
        }
        if event.transition == KeyTransition::Pressed {
            // While a take is recorded, keys go to the take and not into the pattern.
            let record = settings.record.get()? && self.audition.recording().get()?.is_none();
            let tone = Tone {
                pitch,
                start: self.tracker.cursor,
                length: settings.length.get()?,
                velocity: settings.velocity.get()?.0,
            };
            let pending = self.tracker.pending.get_or_insert_with(|| Chord {
                held: BTreeSet::new(),
                tones: vec![],
                record,
                pattern: bar.id,
                revision: bar.source.revision(),
                token: self.audition.stop_token(),
            });
            if pending.held.insert(pitch) {
                if !pending.tones.iter().any(|n| n.pitch == pitch) {
                    pending.tones.push(tone);
                }
                if self.audition.looping() {
                    self.audition.monitor(pitch, Some(tone.velocity));
                } else if self.key.is_some_and(|first| {
                    // Panic or a failure can end the preview while its key is down.
                    self.audition.held().is_some_and(|(_, note)| note == first)
                }) {
                    self.audition.join(pitch)?;
                } else if !self.audition.playing_arrangement() {
                    if let Some(instrument) = self.target.get()? {
                        // The next key of the chord starts the preview instead.
                        if let Some(reason) = self.audition.refusal(instrument, pitch) {
                            self.message.set(reason)?;
                        } else if self.audition.press(instrument, pitch)? {
                            self.key = Some(pitch);
                        }
                    } else {
                        self.message
                            .set("Choose an instrument to audition".into())?;
                    }
                }
            }
            return Ok(());
        }
        let Some(pending) = self.tracker.pending.as_mut() else {
            return Ok(());
        };
        if pending.held.contains(&pitch) {
            self.audition.monitor(pitch, None);
        }
        if !pending.held.remove(&pitch) {
            return Ok(());
        }
        if !pending.held.is_empty() {
            if self.key.is_some() {
                self.audition.leave(pitch);
            }
            return Ok(());
        }
        // The last key ends the audition that the first one started.
        if let Some(first) = self.key.take()
            && self.audition.held().is_some_and(|(_, note)| note == first)
        {
            self.audition.pointer_up()?;
        }
        let Some(chord) = self.tracker.pending.take() else {
            return Ok(());
        };
        if chord.record && Rc::ptr_eq(&chord.token, &self.audition.stop_token()) {
            let end = bar.length.as_u64();
            self.insert(&chord.tones, chord.pattern, chord.revision)?;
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

    fn cursor_changed(&mut self) -> Result<(), RuntimeError> {
        self.tracker.digits.clear();
        self.options.follow.set(false)?;
        if self.tracker.compact_voice(self.tracker.voice) {
            self.tracker.field = 0;
        }
        self.marked = self.tracker.range_ids();
        self.publish_selection()
    }
    fn change_field(&self, delta: i64, reset: bool) -> Result<(), RuntimeError> {
        let length = self.options.tracker.length.get()?;
        self.write_field(|n| {
            let value = match self.tracker.field {
                0 => properties::Field::Pitch
                    .parse_integer(i64::from(n.pitch.as_u8()) + delta)
                    .ok(),
                1 if reset => Some(NoteValue::Velocity(NoteVelocity::new(UnitValue::MAX))),
                1 => {
                    let level =
                        (n.velocity.as_unit().as_normalized().as_f32() * 127.).round() as i64;
                    properties::Field::Velocity
                        .parse_integer(level + delta)
                        .ok()
                }
                2 if reset => Some(NoteValue::Length(length)),
                2 => n
                    .duration
                    .unwrap_or(self.snap)
                    .as_u64()
                    .checked_add_signed(delta)
                    .filter(|n| *n > 0)
                    .map(|v| NoteValue::Length(TickSpan::new(v))),
                _ if reset => Some(NoteValue::Start(anchor(n.start, self.tracker.spacing))),
                _ => n
                    .start
                    .as_u64()
                    .checked_add_signed(delta)
                    .map(|v| NoteValue::Start(ClipTick::new(v))),
            };
            value.ok_or_else(|| "Outside the note range".into())
        })
    }

    fn write_field(
        &self,
        field: impl Fn(&perty_project::notes::Note) -> Result<NoteValue, crate::document::Error>,
    ) -> Result<(), RuntimeError> {
        let Ok(bar) = &self.bar else {
            return Ok(());
        };
        let ids = self.tracker.range_ids();
        if ids.is_empty() {
            return Ok(());
        }
        match properties::changes_by(&bar.source, bar.id, &ids, field, bar.poly) {
            Ok(ops) => self.batch(ops),
            Err(e) => self.message.set(e.to_string()),
        }
    }

    fn move_voice(&self, forward: bool) -> Result<(), RuntimeError> {
        let Some(note) = self.tracker.current() else {
            return Ok(());
        };
        let Some(lane) = self
            .tracker
            .voice
            .checked_add_signed(if forward { 1 } else { -1 })
            .and_then(|v| u8::try_from(v).ok())
        else {
            return self.message.set("Outside the stored voice range".into());
        };
        self.apply(Op::Editor(EditorEdit::SetNoteLane {
            note,
            lane: Some(VoiceLaneIndex::new(lane)),
        }))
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
            pert_ui::FocusDirection::Forward => occupied.find(|&v| v > t.voice),
        };
        let Some(next) = next else {
            return Ok(InputOutcome::Ignored);
        };
        t.origin = None;
        t.voice = next;
        t.reveal();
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
        if self.tracker.field != 0
            && self.tracker.pending.is_none()
            && !k.modifiers().primary()
            && !k.modifiers().alt
            && self.numeric_key(event)?
        {
            cx.invalidate(Invalidation::Paint);
            return Ok(done);
        }
        if self.tracker.field == 0
            && (!k.modifiers().primary() && !k.modifiers().alt
                || event.transition == KeyTransition::Released)
            && let Some(step) = semitone(event.code)
        {
            self.chord(step, event)?;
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
        let t = &mut self.tracker;
        let row = (t.cursor.as_u64() / t.spacing.as_u64()) as usize;

        let max = t.max_voice();
        let previous = (anchor(t.cursor, t.spacing), t.voice);
        let fields = if t.compact_voice(t.voice) { 1 } else { 4 };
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
                t.field = if t.compact_voice(t.voice) { 0 } else { 3 };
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
                self.cursor_changed()?;
                self.options.inspect.set(true)?;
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
                self.change_field(if key == Minus { -1 } else { 1 }, key == Delete)?;
                return Ok(done);
            }
            Delete if !t.range_ids().is_empty() => {
                self.cursor_changed()?;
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
