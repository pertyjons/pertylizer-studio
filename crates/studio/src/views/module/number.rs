//! A number that becomes a text draft in place. Cells center it and show a
//! rounded value; trees show every digit and grow with them.
use super::{
    binding::{Bound, Scalar, Target},
    field::Readout,
};
use pert_ui::{
    DraftEditor, DraftEditorController, DraftSelection, KeyCode, KeyEvent, KeyTransition,
    KeyboardState, PointerButton, PointerEvent, PointerKind, SemanticAction, SemanticRole,
    SemanticValue, Semantics, SetNumberOutcome, TextStyle,
    component::*,
    parameter::{EditOutcome, ParameterSpec, Revision},
};

pub(super) trait Number: Scalar + Copy {
    fn exact(self, readout: &Readout) -> String;
    fn compact(self, readout: &Readout) -> String;
    fn parse(token: &str) -> Option<Self>;
    fn stepped(self, _: &ParameterSpec<Self>, _: i64) -> Option<Self> {
        None
    }
}
impl Number for f32 {
    fn exact(self, readout: &Readout) -> String {
        readout.exact(self)
    }
    fn compact(self, readout: &Readout) -> String {
        readout.compact(self)
    }
    fn parse(token: &str) -> Option<Self> {
        token.parse::<Self>().ok().filter(|v| v.is_finite())
    }
}
impl Number for i64 {
    fn exact(self, readout: &Readout) -> String {
        readout.whole(self)
    }
    fn compact(self, readout: &Readout) -> String {
        readout.whole(self)
    }
    fn parse(token: &str) -> Option<Self> {
        token.parse().ok()
    }
    fn stepped(self, spec: &ParameterSpec<Self>, steps: i64) -> Option<Self> {
        let next = self.checked_add(steps)?;
        spec.validate(&next).ok().map(|()| next)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// Centered in a fixed cell, rounded and with its unit.
    Cell,
    /// Centered in a framed box with step arrows.
    Stepper,
    /// Left aligned with every digit. A label beside it carries the unit.
    Row,
}

pub(super) struct NumberValue<T: Number> {
    bound: Bound<T>,
    target: Target,
    readout: Readout,
    label: String,
    place: Place,
    draft: DraftEditorController,
    revision: Option<Revision>,
    editor: Option<WidgetId>,
    text: String,
    shown: String,
    hovered: bool,
    invalid: bool,
}

const ARROWS: f32 = 18.0;

impl<T: Number> NumberValue<T> {
    pub fn new(
        bound: Bound<T>,
        target: Target,
        readout: Readout,
        label: &str,
        place: Place,
    ) -> Self {
        Self {
            bound,
            target,
            readout,
            label: label.to_owned(),
            place,
            draft: DraftEditorController::new(),
            revision: None,
            editor: None,
            text: String::new(),
            shown: String::new(),
            hovered: false,
            invalid: false,
        }
    }

    fn begin(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let current = self.bound.parameter.snapshot().get()?;
        if let Some(editor) = &self.editor {
            self.invalid = false;
            self.revision = Some(current.revision);
            self.draft.begin(
                cx,
                &current.base.exact(&self.readout),
                None,
                DraftSelection::All,
            )?;
            cx.request_focus_for(editor)?;
            cx.invalidate(Invalidation::Layout);
        }
        Ok(())
    }

    fn commit(
        &self,
        cx: &mut EventContext,
        revision: Revision,
        value: T,
    ) -> Result<bool, RuntimeError> {
        Ok(matches!(
            self.bound
                .parameter
                .begin_edit(cx, revision)?
                .commit(value)?,
            EditOutcome::Submitted { .. } | EditOutcome::Committed { .. }
        ))
    }

    /// The native value of text in the readout's unit, if the field takes it.
    fn typed(&self, text: &str) -> Option<T> {
        let token = self.readout.native_token(text.trim())?;
        T::parse(&token).filter(|_| self.target.accepts(&token))
    }

    /// Commits a typed value. One beyond the travel extends it, so the number
    /// is kept exactly.
    fn submit(
        &self,
        cx: &mut EventContext,
        revision: Revision,
        value: T,
    ) -> Result<bool, RuntimeError> {
        let parameter = &self.bound.parameter;
        let mut revision = revision;
        if parameter.spec()?.validate(&value).is_err() {
            if parameter.snapshot().get()?.revision != revision {
                return Ok(false);
            }
            self.bound.admit(&value)?;
            revision = parameter.snapshot().get()?.revision;
        }
        self.commit(cx, revision, value)
    }

    fn step(&self, cx: &mut EventContext, steps: i64) -> Result<bool, RuntimeError> {
        let snapshot = self.bound.parameter.snapshot().get()?;
        match snapshot.base.stepped(&self.bound.parameter.spec()?, steps) {
            Some(next) => self.commit(cx, snapshot.revision, next),
            None => Ok(false),
        }
    }

    fn arrows(&self) -> f32 {
        if self.place == Place::Stepper {
            ARROWS
        } else {
            0.0
        }
    }
}

impl<T: Number> Component for NumberValue<T> {
    fn take_children(&mut self) -> Vec<Element> {
        vec![Element::new(
            "editor",
            DraftEditor::new(self.draft.clone()).style(TextStyle::Body),
        )]
    }
    fn retain_initial_children(&self) -> bool {
        true
    }
    fn child_visible(&self, _: &str) -> bool {
        self.draft.is_active()
    }
    fn focusable(&self) -> bool {
        !self.draft.is_active()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let source = self.bound.parameter.snapshot();
        let snapshot = if self.place == Place::Row {
            cx.read(&source)?
        } else {
            cx.read_paint(&source)?
        };
        let value = *snapshot.preview_or_base();
        self.text = value.exact(&self.readout);
        self.shown = match self.place {
            Place::Row => self.text.clone(),
            _ => self.readout.with_unit(&value.compact(&self.readout)),
        };
        if self.draft.is_active() && self.revision.is_some_and(|rev| rev != snapshot.revision) {
            self.draft.end();
        }
        self.hovered = cx.hovered();
        self.editor = cx.children().first().map(|child| child.id().clone());
        Ok(())
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        let minimum = cx.text("00000", None, TextStyle::Body)?.size();
        if self.place == Place::Row {
            let text = cx.text(&self.shown, None, TextStyle::Body)?.size();
            return Ok(Size::new(
                minimum.width().max(text.width()),
                minimum.height(),
            )?);
        }
        Ok(Size::new(
            space.width().unwrap_or(minimum.width() + self.arrows()),
            minimum.height(),
        )?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        if self.draft.is_active() {
            let height = cx
                .measurement()
                .text("0", None, TextStyle::Body)?
                .size()
                .height()
                .min(size.height());
            let width = (size.width() - self.arrows()).max(0.0);
            cx.place(
                0,
                Rect::new(0.0, (size.height() - height) / 2.0, width, height)?,
            )?;
        }
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        let size = p.size();
        if self.place == Place::Stepper {
            let state = ControlState::new()
                .hovered(self.hovered)
                .focused(p.focus_within())
                .invalid(self.draft.is_active() && self.invalid);
            p.field_frame(Rect::from_size(size), state)?;
            let x = size.width() - ARROWS / 2.0;
            let color = p.color(ColorRole::Muted);
            for (tip, base) in [(0.26, 0.40), (0.74, 0.60)] {
                let (tip, base) = (size.height() * tip, size.height() * base);
                p.stroke_polyline(
                    &[
                        Point::new(x - 3.5, base)?,
                        Point::new(x, tip)?,
                        Point::new(x + 3.5, base)?,
                    ],
                    StrokeStyle::new(Length::new(1.4)?).with_cap(pert_ui::LineCap::Round),
                    color,
                )?;
            }
        }
        if self.draft.is_active() {
            if self.invalid && self.place != Place::Stepper {
                let error = p.color(ColorRole::Error);
                p.fill_line(
                    Rect::new(0.0, size.height() - 1.0, size.width(), 1.0)?,
                    error,
                );
            }
            return Ok(());
        }
        let style = if self.place == Place::Cell {
            TextStyle::MonospaceCaption
        } else {
            TextStyle::Body
        };
        let layout = p.text(&self.shown, None, style)?;
        let space = size.width() - self.arrows();
        let x = if self.place == Place::Row {
            0.0
        } else {
            ((space - layout.size().width()) / 2.0).max(0.0)
        };
        let color = p.color(ColorRole::OnSurface);
        layout.paint(
            p,
            Point::new(x, (size.height() - layout.size().height()) / 2.0)?,
            color,
        )?;
        if self.place != Place::Stepper && p.focus_within() {
            p.focus_ring(
                Rect::from_size(size),
                Shape::rounded(Length::new(p.metric(MetricRole::CornerRadius))?),
            )?;
        }
        Ok(())
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        if self.draft.is_active() || event.kind() != PointerKind::Press(PointerButton::Primary) {
            return Ok(InputOutcome::Ignored);
        }
        if self.place == Place::Stepper
            && let Some(local) = cx.to_local(event.position())
            && let Some(size) = cx.size()
            && local.x() >= size.width() - ARROWS
        {
            cx.request_focus();
            let up = local.y() < size.height() / 2.0;
            self.step(cx, if up { 1 } else { -1 })?;
            return Ok(InputOutcome::Handled);
        }
        self.begin(cx)?;
        Ok(InputOutcome::Handled)
    }
    fn text_command(
        &mut self,
        cx: &mut EventContext,
        command: pert_ui::TextCommand,
    ) -> Result<pert_ui::TextCommandOutcome, RuntimeError> {
        if matches!(command, pert_ui::TextCommand::BeginEdit) {
            self.begin(cx)?;
            Ok(pert_ui::TextCommandOutcome::Handled)
        } else {
            Ok(pert_ui::TextCommandOutcome::NotAnEditor)
        }
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        _: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.transition != KeyTransition::Pressed {
            return Ok(InputOutcome::Ignored);
        }
        match (self.revision.filter(|_| self.draft.is_active()), event.code) {
            (None, KeyCode::Enter | KeyCode::F2) => self.begin(cx)?,
            (None, KeyCode::ArrowUp) if self.place == Place::Stepper => {
                self.step(cx, 1)?;
            }
            (None, KeyCode::ArrowDown) if self.place == Place::Stepper => {
                self.step(cx, -1)?;
            }
            (None, KeyCode::Backspace) if self.place == Place::Stepper => {
                let revision = self.bound.parameter.snapshot().get()?.revision;
                let default = self.bound.parameter.spec()?.default_value();
                self.commit(cx, revision, default)?;
            }
            (Some(revision), KeyCode::Enter) => {
                let accepted = match self.typed(&self.draft.text()) {
                    Some(value) => self.submit(cx, revision, value)?,
                    None => false,
                };
                self.invalid = !accepted;
                if accepted {
                    self.draft.end();
                    cx.request_focus();
                }
            }
            (Some(_), KeyCode::Escape) => {
                self.draft.end();
                cx.request_focus();
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Layout);
        Ok(InputOutcome::Handled)
    }
    /// The number is in the unit of the readout, as when it is typed.
    fn set_number(
        &mut self,
        cx: &mut EventContext,
        number: f64,
    ) -> Result<SetNumberOutcome, RuntimeError> {
        let snapshot = self.bound.parameter.snapshot().get()?;
        if self.draft.is_active() || snapshot.edit_source.is_some() {
            return Ok(SetNumberOutcome::Unavailable);
        }
        // Adding zero turns -0 into 0.
        let Some(value) = self.typed(&(number + 0.0).to_string()) else {
            return Ok(SetNumberOutcome::Refused);
        };
        if snapshot.base == value {
            return Ok(SetNumberOutcome::Set);
        }
        match self.submit(cx, snapshot.revision, value) {
            Ok(true) => Ok(SetNumberOutcome::Set),
            Ok(false) => Ok(SetNumberOutcome::Refused),
            Err(RuntimeError::Binding(_)) => Ok(SetNumberOutcome::Unavailable),
            Err(error) => Err(error),
        }
    }
    fn focus_within_changed(
        &mut self,
        cx: &mut EventContext,
        within: bool,
    ) -> Result<(), RuntimeError> {
        if !within && self.draft.is_active() {
            self.draft.end();
        }
        cx.invalidate(Invalidation::Layout);
        Ok(())
    }
    fn inspect(&self) -> ComponentDetails {
        ComponentDetails {
            semantics: Some(
                Semantics::new(SemanticRole::TextInput)
                    .name(self.label.clone())
                    .value(SemanticValue::Text(self.text.clone()))
                    .invalid(self.draft.is_active() && self.invalid)
                    .enabled_actions([SemanticAction::SetValue]),
            ),
            ..Default::default()
        }
    }
}
