//! Pointer and keyboard gestures on the dial.
use super::*;
use pert_ui::parameter::EditError;

/// What a key asks for: a value, a share of the turn or the default.
#[derive(Clone, Copy)]
enum Target {
    At(f32),
    By(f32),
    Default,
}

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
                if self.begin(cx, Gesture::Drag { y })? =>
            {
                cx.request_focus();
                if self
                    .clicks
                    .press(cx.now(), e.position(), PointerButton::Primary)
                    > 1
                {
                    // A double-click restores the exact default.
                    self.clicks.reset();
                    self.preview_default(cx)?;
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
                self.finish(cx)?;
            }
            // The wheel stays here during another gesture, and at an end, but does
            // nothing then: the host hears of no edit.
            PointerKind::Scroll(delta) if cx.focused() && self.editable && delta.y() != 0.0 => {
                let fine = if cx.modifiers().shift { FINE } else { 1.0 };
                let turns = -delta.y().signum() * STEP * fine;
                if self.active.is_none()
                    && self.steps(turns)?
                    && self.begin(cx, Gesture::Drag { y })?
                {
                    self.step(cx, turns)?;
                    self.finish(cx)?;
                }
            }
            // Until the answer comes, neither is for what lies behind.
            PointerKind::Press(PointerButton::Primary) if self.waiting => cx.request_focus(),
            PointerKind::Scroll(delta) if cx.focused() && self.waiting && delta.y() != 0.0 => {}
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
        let target = match key {
            KeyCode::Home => Target::At(self.scale.low as f32),
            KeyCode::End => Target::At(self.scale.high as f32),
            KeyCode::Backspace => Target::Default,
            KeyCode::PageUp => Target::By(10.0 * step),
            KeyCode::PageDown => Target::By(-10.0 * step),
            KeyCode::ArrowUp | KeyCode::ArrowRight => Target::By(step),
            KeyCode::ArrowDown | KeyCode::ArrowLeft => Target::By(-step),
            _ => return Ok(InputOutcome::Ignored),
        };
        let modifiers = k.modifiers();
        let plain = !modifiers.control && !modifiers.alt && !modifiers.super_key;
        let reach = |knob: &mut Self, cx: &mut EventContext| match target {
            Target::At(end) => {
                let spec = knob.parameter.spec()?;
                knob.preview(cx, end.clamp(spec.minimum(), spec.maximum()))
            }
            Target::By(turns) => knob.step(cx, turns),
            Target::Default => knob.preview_default(cx),
        };
        match e.transition {
            KeyTransition::Pressed if plain && self.begin(cx, Gesture::Key(e.code))? => {
                reach(self, cx)?;
            }
            KeyTransition::Repeated if held => reach(self, cx)?,
            // Another gesture goes on or waits for its answer, and the key is not for
            // what lies behind.
            KeyTransition::Pressed | KeyTransition::Repeated
                if plain && (self.active.is_some() || self.waiting) => {}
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
        // Adding zero turns -0 into 0.
        let value = number as f32 + 0.0;
        // The bounds hold for what was asked, before it is rounded. Each is also the
        // decimal it is shown as.
        let (low, high) = (spec.minimum(), spec.maximum());
        let range = InspectValue::decimal(low).min(low.into())
            ..=InspectValue::decimal(high).max(high.into());
        if !range.contains(&number) || spec.validate(&value).is_err() {
            return Ok(SetNumberOutcome::Refused);
        }
        if snapshot.base == value {
            return Ok(SetNumberOutcome::Set);
        }
        let Some(edit) = allowed(self.parameter.begin_edit(cx, snapshot.revision))? else {
            return Ok(SetNumberOutcome::Unavailable);
        };
        let ended = match allowed(edit.update(value).and_then(|_| edit.commit(value)))? {
            // The host did not take the preview or the value, which can end the edit.
            None => edit.outcome()?,
            ended => ended,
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
