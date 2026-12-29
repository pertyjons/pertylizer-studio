//! Pointer and keyboard gestures on the dial.
use super::*;
use pert_ui::parameter::EditError;

impl ProgressiveKnob {
    pub(super) fn pointer_gesture(
        &mut self,
        cx: &mut EventContext,
        e: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let y = e.position().y();
        let dragging = matches!(
            self.active.as_ref().map(|a| a.gesture),
            Some(Gesture::Drag { .. })
        );
        match e.kind() {
            PointerKind::Press(PointerButton::Primary) if self.read_only => {
                cx.request_focus();
            }
            PointerKind::Press(PointerButton::Primary)
                if self.begin(cx, Gesture::Drag { y, moved: false })? =>
            {
                cx.request_focus();
                if self
                    .clicks
                    .press(cx.now(), e.position(), PointerButton::Primary)
                    > 1
                {
                    // A double-click restores the exact default.
                    self.clicks.reset();
                    let default = self.default_value()?;
                    self.reach_value(default)?;
                    self.finish(cx)?;
                } else {
                    cx.capture_pointer()?;
                }
            }
            PointerKind::Move if dragging => self.move_to(cx, y)?,
            PointerKind::Release(PointerButton::Primary) if dragging => {
                if !e.is_outside() {
                    self.move_to(cx, y)?;
                }
                if matches!(
                    self.active.as_ref().map(|a| a.gesture),
                    Some(Gesture::Drag { moved: false, .. })
                ) {
                    // A click without movement records no edit.
                    self.cancel(cx);
                } else {
                    self.finish(cx)?;
                }
            }
            PointerKind::Scroll(delta)
                if cx.focused() && delta.y() != 0.0 && self.active.is_none() =>
            {
                let fine = if cx.modifiers().shift { FINE } else { 1.0 };
                if self.begin(cx, Gesture::Drag { y, moved: false })? {
                    if let Some(from) = self.active.as_ref().map(|a| a.position) {
                        self.reach(from - delta.y().signum() * STEP * fine)?;
                    }
                    self.finish(cx)?;
                }
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        Ok(InputOutcome::Handled)
    }

    pub(super) fn dial_key(
        &mut self,
        cx: &mut EventContext,
        e: KeyEvent,
        k: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        let key = k.control_key(e);
        if key == KeyCode::Escape && self.active.is_some() {
            self.cancel(cx);
            return Ok(InputOutcome::Handled);
        }
        let held = self.active.as_ref().map(|a| a.gesture) == Some(Gesture::Key(e.code));
        if held && e.transition == KeyTransition::Released {
            self.finish(cx)?;
            return Ok(InputOutcome::Handled);
        }
        let step = STEP * if k.modifiers().shift { FINE } else { 1.0 };
        // Relative to the gesture's position, read once it has begun.
        let target = match key {
            KeyCode::Home => Target::At(0.0),
            KeyCode::End => Target::At(1.0),
            KeyCode::Backspace => Target::Default,
            KeyCode::PageUp => Target::By(10.0 * step),
            KeyCode::PageDown => Target::By(-10.0 * step),
            KeyCode::ArrowUp | KeyCode::ArrowRight => Target::By(step),
            KeyCode::ArrowDown | KeyCode::ArrowLeft => Target::By(-step),
            _ => return Ok(InputOutcome::Ignored),
        };
        let modifiers = k.modifiers();
        let reach = |knob: &mut Self| match target {
            Target::At(position) => knob.reach(position),
            Target::By(delta) => match knob.active.as_ref().map(|a| a.position) {
                Some(from) => knob.reach(from + delta),
                None => Ok(()),
            },
            // Backspace restores the exact default, as on pert-ui's knob.
            Target::Default => {
                let default = knob.default_value()?;
                knob.reach_value(default)
            }
        };
        match e.transition {
            KeyTransition::Pressed
                if !modifiers.control
                    && !modifiers.alt
                    && !modifiers.super_key
                    && self.begin(cx, Gesture::Key(e.code))? =>
            {
                reach(self)?;
            }
            KeyTransition::Repeated if held => reach(self)?,
            _ => return Ok(InputOutcome::Ignored),
        }
        Ok(InputOutcome::Handled)
    }

    /// One whole edit to `number`, which can lie outside the scale as a typed value can.
    pub(super) fn set_exact(
        &mut self,
        cx: &mut EventContext,
        number: f64,
    ) -> Result<SetNumberOutcome, RuntimeError> {
        let snapshot = self.parameter.snapshot().get()?;
        if !self.editable || self.active.is_some() || snapshot.edit_source.is_some() {
            return Ok(SetNumberOutcome::Unavailable);
        }
        let spec = self.parameter.spec()?;
        let value = number as f32;
        // The bounds hold for what was asked, before it is rounded. Each is also the
        // decimal it is shown as.
        let both = |bound: f32| (f64::from(bound), decimal(bound));
        let (low, high) = (both(spec.minimum()), both(spec.maximum()));
        let range = low.0.min(low.1)..=high.0.max(high.1);
        if !range.contains(&number) || spec.validate(&value).is_err() {
            return Ok(SetNumberOutcome::Refused);
        }
        if snapshot.base == value {
            return Ok(SetNumberOutcome::Set);
        }
        let Some(edit) = allowed(self.parameter.begin_edit(cx, snapshot.revision))? else {
            return Ok(SetNumberOutcome::Unavailable);
        };
        let ended = match allowed(edit.update(value))? {
            Some(_) => allowed(edit.commit(value))?,
            // The host did not take the preview, which can end the edit.
            None => None,
        };
        let ended = match ended {
            Some(ended) => Some(ended),
            None => edit.outcome()?,
        };
        Ok(match ended {
            Some(EditOutcome::Committed { .. } | EditOutcome::Submitted { .. }) => {
                self.refused = None;
                cx.invalidate(Invalidation::Paint);
                SetNumberOutcome::Set
            }
            Some(EditOutcome::Rejected(EditError::InvalidValue(_) | EditError::RejectedByHost)) => {
                SetNumberOutcome::Refused
            }
            _ => SetNumberOutcome::Unavailable,
        })
    }
}

/// `None` when the parameter's binding refuses, which is no failure of the interface.
fn allowed<T>(result: Result<T, RuntimeError>) -> Result<Option<T>, RuntimeError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(RuntimeError::Binding(_)) => Ok(None),
        Err(error) => Err(error),
    }
}
