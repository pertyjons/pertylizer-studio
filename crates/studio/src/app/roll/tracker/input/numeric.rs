//! Digits typed into Tracker fields.
use super::*;

impl Roll {
    // Capture hex letters before the musical keyboard. Keep an incomplete
    // value local until Enter so a long duration is still one history edit.
    pub(super) fn numeric_key(&mut self, event: KeyEvent) -> Result<bool, RuntimeError> {
        use KeyCode::*;
        let t = &mut self.tracker;
        let digit = match event.code {
            Digit0 => '0',
            Digit1 => '1',
            Digit2 => '2',
            Digit3 => '3',
            Digit4 => '4',
            Digit5 => '5',
            Digit6 => '6',
            Digit7 => '7',
            Digit8 => '8',
            Digit9 => '9',
            KeyA => 'A',
            KeyB => 'B',
            KeyC => 'C',
            KeyD => 'D',
            KeyE => 'E',
            KeyF => 'F',
            Enter | Backspace | Escape if !t.digits.is_empty() => {
                if event.transition == KeyTransition::Pressed {
                    match event.code {
                        Enter => self.commit_digits()?,
                        Backspace => {
                            t.digits.pop();
                            self.message.set(String::new())?;
                        }
                        _ => {
                            t.digits.clear();
                            self.message.set(String::new())?;
                        }
                    }
                }
                return Ok(true);
            }
            _ => return Ok(false),
        };
        if event.transition != KeyTransition::Pressed {
            return Ok(true);
        }
        if !t.hex && digit.is_ascii_alphabetic() {
            self.message.set("Decimal entry uses digits 0–9".into())?;
        } else if t.range_ids().is_empty() {
            self.message
                .set("Select a note before entering a value".into())?;
        } else if t.digits.len()
            >= if t.field == 1 {
                if t.hex { 2 } else { 3 }
            } else if t.hex {
                6
            } else {
                8
            }
        {
            self.message
                .set("Value too long. Use Backspace or Escape".into())?;
        } else {
            t.digits.push(digit);
            self.options.follow.set(false)?;
            self.message.set(String::new())?;
        }
        Ok(true)
    }

    fn commit_digits(&mut self) -> Result<(), RuntimeError> {
        let t = &self.tracker;
        if t.range_ids().is_empty() {
            return Ok(());
        };
        let Ok(value) = i64::from_str_radix(&t.digits, if t.hex { 16 } else { 10 }) else {
            return self.message.set("Invalid number".into());
        };
        self.message.set(String::new())?;
        let field = match t.field {
            1 => properties::Field::Velocity.parse_integer(value),
            2 if value > 0 => properties::Field::Length.parse_integer(value),
            3 => {
                let offset = value.unsigned_abs();
                if offset >= t.spacing.as_u64() {
                    return self.message.set("Offset must fit within this row".into());
                }
                self.write_field(|n| {
                    Ok(NoteValue::Start(ClipTick::new(
                        anchor(n.start, t.spacing).as_u64() + offset,
                    )))
                })?;
                if self.message.get()?.is_empty() {
                    self.tracker.digits.clear();
                }
                return Ok(());
            }
            _ => return self.message.set("Length must be positive".into()),
        };
        let Ok(field) = field else {
            return self
                .message
                .set("Velocity must be between 00 and 7F (0–127)".into());
        };
        self.write_field(|_| Ok(field))?;
        if self.message.get()?.is_empty() {
            self.tracker.digits.clear();
        }
        Ok(())
    }
}
