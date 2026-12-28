//! Typing in the columns of notes, the same in a pattern and over the whole song.
use super::{commands::Code, *};
use crate::document::Error;
use articulation::{Percent, Shade};
use perty_project::{authoring::revision::ProjectSnapshot, notes::Note};
use properties::NoteValue;

/// The notes that an edit changes, by pattern.
pub(super) type Targets = BTreeMap<PatternId, BTreeSet<NoteId>>;

pub(super) fn digit(key: KeyCode) -> Option<char> {
    use KeyCode::*;
    [
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ]
    .into_iter()
    .zip('0'..='9')
    .find_map(|(code, digit)| (code == key).then_some(digit))
}

/// A change of how the notes are played.
#[derive(Clone, Copy)]
pub(super) enum Command {
    Switch(Code, bool),
    Set(Shade, Percent),
    Step(Shade, f64),
}

impl Command {
    pub fn ops(self, snapshot: &ProjectSnapshot, targets: &Targets) -> Result<Vec<Op>, Error> {
        over(targets, |pattern, ids| match self {
            Self::Switch(code, on) => code.switch(snapshot, pattern, ids, on),
            Self::Set(shade, level) => shade.set(snapshot, pattern, ids, Some(level)),
            Self::Step(shade, delta) => shade.step(snapshot, pattern, ids, delta),
        })
    }
}

/// The operations for every pattern as one edit. The project seed that some need comes once,
/// and last, so that the others keep their positions.
pub(super) fn over(
    targets: &Targets,
    edit: impl Fn(PatternId, &BTreeSet<NoteId>) -> Result<Vec<Op>, Error>,
) -> Result<Vec<Op>, Error> {
    let mut ops = Vec::new();
    let mut seed = None;
    for (pattern, ids) in targets {
        for op in edit(*pattern, ids)? {
            if matches!(op, Op::SetProjectSeed(_)) {
                seed = Some(op);
            } else {
                ops.push(op);
            }
        }
    }
    ops.extend(seed);
    Ok(ops)
}

/// An editor with a cursor in one column of a note, and with notes that keys change.
pub(super) trait Entry {
    /// What is typed and waits for Enter.
    fn digits(&mut self) -> &mut String;
    /// The command that was last chosen or typed.
    fn chosen(&mut self) -> &mut Option<Code>;
    fn settings(&self) -> &Settings;
    fn field(&self) -> usize;
    fn hex(&self) -> bool;
    fn spacing(&self) -> TickSpan;
    /// The step from which an automatic length is changed.
    fn snap(&self) -> Result<TickSpan, RuntimeError>;
    /// The commands of the note under the cursor.
    fn codes(&self) -> Vec<Code>;
    /// Whether there are notes to change.
    fn any(&self) -> bool;
    /// Whether all of them have the command.
    fn all_have(&self, code: Code) -> bool;
    fn message(&self) -> &Signal<String>;
    fn stop_following(&self) -> Result<(), RuntimeError>;
    fn write_values(
        &self,
        value: &dyn Fn(&Note) -> Result<NoteValue, Error>,
    ) -> Result<(), RuntimeError>;
    /// Puts every note this long after the start of its row.
    fn write_offset(&self, offset: TickSpan) -> Result<(), RuntimeError>;
    fn write_command(&self, command: Command) -> Result<(), RuntimeError>;

    fn say(&self, text: &str) -> Result<(), RuntimeError> {
        self.message().set(text.to_owned())
    }

    fn command(&mut self) -> Option<Code> {
        let codes = self.codes();
        commands::current(*self.chosen(), &codes)
    }

    // Capture hex letters before the musical keyboard. Keep an incomplete
    // value local until Enter so a long duration is still one history edit.
    fn numeric_key(&mut self, event: KeyEvent) -> Result<bool, RuntimeError> {
        use KeyCode::*;
        let (field, hex) = (self.field(), self.hex());
        let digit = match event.code {
            KeyA => 'A',
            KeyB => 'B',
            KeyC => 'C',
            KeyD => 'D',
            KeyE => 'E',
            KeyF => 'F',
            Enter | Backspace | Escape if !self.digits().is_empty() => {
                if event.transition == KeyTransition::Pressed {
                    match event.code {
                        Enter => self.commit_digits()?,
                        Backspace => {
                            self.digits().pop();
                            self.say("")?;
                        }
                        _ => {
                            self.digits().clear();
                            self.say("")?;
                        }
                    }
                }
                return Ok(true);
            }
            key => match digit(key) {
                Some(digit) => digit,
                None => return Ok(false),
            },
        };
        if event.transition != KeyTransition::Pressed {
            return Ok(true);
        }
        let longest = match (field, hex) {
            (1, true) => 2,
            (1, false) => 3,
            (_, true) => 6,
            (_, false) => 8,
        };
        if !hex && digit.is_ascii_alphabetic() {
            self.say("Decimal entry uses digits 0–9")?;
        } else if !self.any() {
            self.say("Select a note before entering a value")?;
        } else if self.digits().len() >= longest {
            self.say("Value too long. Use Backspace or Escape")?;
        } else {
            self.digits().push(digit);
            self.stop_following()?;
            self.say("")?;
        }
        Ok(true)
    }

    fn commit_digits(&mut self) -> Result<(), RuntimeError> {
        if !self.any() {
            return Ok(());
        }
        let radix = if self.hex() { 16 } else { 10 };
        let Ok(value) = i64::from_str_radix(self.digits(), radix) else {
            return self.say("Invalid number");
        };
        self.say("")?;
        let field = match self.field() {
            1 => properties::Field::Velocity.parse_integer(value),
            2 if value > 0 => properties::Field::Length.parse_integer(value),
            3 => {
                let offset = TickSpan::new(value.unsigned_abs());
                if offset >= self.spacing() {
                    return self.say("Offset must fit within this row");
                }
                self.write_offset(offset)?;
                return self.done();
            }
            _ => return self.say("Length must be positive"),
        };
        let Ok(field) = field else {
            return self.say("Velocity must be between 00 and 7F (0–127)");
        };
        self.write_values(&|_| Ok(field))?;
        self.done()
    }

    /// Takes the typed value away unless it was refused, so that it can be corrected.
    fn done(&mut self) -> Result<(), RuntimeError> {
        if self.message().get()?.is_empty() {
            self.digits().clear();
        }
        Ok(())
    }

    /// Moves the values of the cursor's column by `delta`, or resets them.
    fn change_field(&self, delta: i64, reset: bool) -> Result<(), RuntimeError> {
        let length = self.settings().length.get()?;
        let snap = self.snap()?;
        let field = self.field();
        if reset && field >= 3 {
            return self.write_offset(TickSpan::new(0));
        }
        self.write_values(&|n| {
            let value = match field {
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
                    .unwrap_or(snap)
                    .as_u64()
                    .checked_add_signed(delta)
                    .filter(|n| *n > 0)
                    .map(|v| NoteValue::Length(TickSpan::new(v))),
                _ => n
                    .start
                    .as_u64()
                    .checked_add_signed(delta)
                    .map(|v| NoteValue::Start(ClipTick::new(v))),
            };
            value.ok_or_else(|| "Outside the note range".into())
        })
    }

    /// Takes the letters and digits of a command. Digits wait for Enter, and are a
    /// percentage in both number formats. `key` follows the keyboard layout.
    fn command_key(&mut self, event: KeyEvent, key: KeyCode) -> Result<bool, RuntimeError> {
        use KeyCode::*;
        let typed = Code::typed(key);
        let digit = digit(event.code);
        let editing = !self.digits().is_empty();
        let ours = typed.is_some()
            || digit.is_some()
            || (editing && matches!(key, Enter | Backspace | Escape | Delete | Minus | Equal));
        if !ours || event.transition != KeyTransition::Pressed {
            return Ok(ours);
        }
        if !self.any() {
            self.say("Select a note before entering a command")?;
            return Ok(true);
        }
        self.stop_following()?;
        self.say("")?;
        match (typed, digit) {
            (Some(code @ Code::Level(_)), _) => *self.digits() = code.letter().to_string(),
            (Some(code), _) => {
                self.digits().clear();
                // On, or off when every selected note has it.
                let on = !self.all_have(code);
                *self.chosen() = Some(code);
                self.write_command(Command::Switch(code, on))?;
            }
            (_, Some(digit)) => {
                if self.digits().is_empty() {
                    let Some(code @ Code::Level(_)) = self.command() else {
                        self.say("Type A, G or P before the number")?;
                        return Ok(true);
                    };
                    self.digits().push(code.letter());
                }
                self.digits().push(digit);
            }
            _ => match key {
                Enter => self.commit_command()?,
                Backspace => {
                    self.digits().pop();
                }
                Minus | Equal => self.say("Press Enter to use the number first")?,
                // Escape and Delete remove what was typed, never a command of the note.
                _ => self.digits().clear(),
            },
        }
        Ok(true)
    }

    fn commit_command(&mut self) -> Result<(), RuntimeError> {
        let typed = self.digits().clone();
        let mut typed = typed.chars();
        let Some(code @ Code::Level(shade)) = typed.next().and_then(Code::of_letter) else {
            return Ok(());
        };
        let command = if typed.as_str().is_empty() {
            Command::Switch(code, true)
        } else {
            match Percent::parse(typed.as_str()) {
                Ok(level) => Command::Set(shade, level),
                Err(error) => return self.say(&error.to_string()),
            }
        };
        self.write_command(command)?;
        if self.message().get()?.is_empty() {
            *self.chosen() = Some(code);
            self.digits().clear();
        }
        Ok(())
    }

    /// Clears the command under the cursor, or moves its level by one percent.
    fn change_command(&mut self, delta: Option<f64>) -> Result<(), RuntimeError> {
        let Some(code) = self.command() else {
            return Ok(());
        };
        let command = match (code, delta) {
            (code, None) => {
                // The cursor stays in place, on the command that comes after.
                let codes = self.codes();
                if !commands::turn(self.chosen(), &codes, true) {
                    commands::turn(self.chosen(), &codes, false);
                }
                Command::Switch(code, false)
            }
            (Code::Level(shade), Some(delta)) => Command::Step(shade, delta),
            (_, Some(_)) => return self.say("This command has no level"),
        };
        self.write_command(command)
    }
}
