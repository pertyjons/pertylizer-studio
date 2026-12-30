//! A progressive dial: each decade of its logarithmic scale takes an equal
//! share of the turn, so slow and fast values are equally easy to set. Its
//! track widens along the turn, as a taper is drawn, so it reads as a
//! different kind of dial from its neighbours; the part above the warm value
//! is drawn in the warning colour. The scale never changes. A typed value
//! outside it keeps its exact value, the pointer rests at the nearer end with
//! a dot beyond it, and a drag continues from where the value would lie on the
//! extended scale. The dial drives the field's own parameter, so its readout
//! follows. The face follows the Orbit study in pert-ui's knob lab.
mod input;
mod paint;
mod scale;
use pert_ui::{
    ColorRole, LineCap, MetricRole, SemanticAction, StrokeStyle,
    component::*,
    parameter::{
        AuthorityStatus, DeliveryStatus, EditOutcome, EditSession, EditToken, Parameter,
        ParameterSpec,
    },
};
pub(crate) use scale::LogScale;
use scale::Travel;

/// The share of the turn one arrow press or wheel step moves, as on pert-ui's knob.
const STEP: f32 = 0.01;
const FINE: f32 = 0.1;
/// The share of the turn one pixel of a drag moves.
const PIXEL: f32 = 1.0 / 200.0;
/// pert-ui's knob scale: 270 degrees, open at the bottom.
const START_DEGREES: f32 = 135.0;
const SWEEP_DEGREES: f32 = 270.0;
/// Segments drawn along the track, so its width can grow smoothly.
const SEGMENTS: u16 = 48;

#[derive(Clone, Copy, PartialEq)]
enum Gesture {
    Drag { y: f32 },
    Key(KeyCode),
}

struct Active {
    edit: EditSession<f32>,
    gesture: Gesture,
    travel: Travel,
    /// Where on its travel a drag is, kept apart from the value so that small
    /// movements accumulate instead of rounding away.
    position: f32,
    changed: bool,
}

pub(crate) struct ProgressiveKnob {
    parameter: Parameter<f32>,
    scale: LogScale,
    value: f32,
    editable: bool,
    read_only: bool,
    /// A finished edit waits for the document's answer. It takes no other edit until
    /// then, but keeps the focus.
    waiting: bool,
    hovered: bool,
    active: Option<Active>,
    clicks: ClickCounter,

    refused: Option<String>,
    /// The proposal whose refusal has been shown. Its answer stays readable, and
    /// must not mark a later edit.
    told: Option<EditToken>,
}

impl ProgressiveKnob {
    pub fn new(parameter: Parameter<f32>, scale: LogScale) -> Self {
        Self {
            parameter,
            scale,
            value: 0.0,
            editable: false,
            read_only: false,
            waiting: false,
            hovered: false,
            active: None,
            clicks: ClickCounter::new(),

            refused: None,
            told: None,
        }
    }

    fn shown(&self) -> Result<f32, RuntimeError> {
        let snapshot = self.parameter.snapshot().get()?;
        Ok(*snapshot.preview_or_base())
    }

    fn begin(&mut self, cx: &mut EventContext, gesture: Gesture) -> Result<bool, RuntimeError> {
        if !self.editable || self.active.is_some() {
            return Ok(false);
        }
        // An edit can have been sent since the last update.
        if let Some(status) = self.parameter.authority_status()
            && matches!(status.get()?, AuthorityStatus::Pending(_))
        {
            self.editable = false;
            self.waiting = true;
            self.clicks.reset();
            return Ok(false);
        }
        let snapshot = self.parameter.snapshot().get()?;
        let edit = match self.parameter.begin_edit(cx, snapshot.revision) {
            Ok(edit) => edit,
            Err(error @ RuntimeError::Binding(_)) => {
                self.refused = Some(error.to_string());
                self.clicks.reset();
                cx.invalidate(Invalidation::Paint);
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        self.refused = None;
        let travel = self.scale.travel(snapshot.base, &self.parameter.spec()?)?;
        self.active = Some(Active {
            edit,
            gesture,
            position: travel.position(snapshot.base)?,
            travel,
            changed: false,
        });
        Ok(true)
    }

    /// Previews an exact value. The gesture ends if the edit takes no more.
    fn preview(&mut self, cx: &mut EventContext, value: f32) -> Result<(), RuntimeError> {
        if value != self.shown()?
            && let Some(active) = &mut self.active
        {
            active.changed = true;
            if let Err(reason) = answered(&active.edit, active.edit.update(value))? {
                self.cancel(cx);
                self.refused = Some(reason);
            }
        }
        Ok(())
    }

    /// Previews a value that a gesture leads to. Rounding never takes the value the
    /// other way, and neither does a step down from zero, which is below the scale.
    fn advance(&mut self, cx: &mut EventContext, value: f32, up: bool) -> Result<(), RuntimeError> {
        if leads(self.shown()?, value, up) {
            self.clicks.reset();
            self.preview(cx, value)?;
        }
        Ok(())
    }

    /// Moves by a share of the turn, as one press of a key does.
    fn step(&mut self, cx: &mut EventContext, turns: f32) -> Result<(), RuntimeError> {
        let shown = self.shown()?;
        if let Some(active) = &self.active {
            let value = active.travel.step(shown, turns)?;
            self.advance(cx, value, turns > 0.0)?;
        }
        Ok(())
    }

    /// Whether a step from the present value would change it.
    fn steps(&self, turns: f32) -> Result<bool, RuntimeError> {
        let shown = self.shown()?;
        let travel = self.scale.travel(shown, &self.parameter.spec()?)?;
        Ok(leads(shown, travel.step(shown, turns)?, turns > 0.0))
    }

    fn finish(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        // Dropping an edit that changed nothing cancels it.
        if let Some(active) = self.active.take().filter(|active| active.changed) {
            let value = self.shown()?;
            match answered(&active.edit, active.edit.commit(value))? {
                Ok(EditOutcome::Rejected(reason)) => self.refused = Some(reason.to_string()),
                Ok(_) => {}
                Err(reason) => self.refused = Some(reason),
            }
        }
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut EventContext) {
        // Dropping the session cancels the edit and restores the value.
        self.active = None;
        self.clicks.reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }

    fn move_to(&mut self, cx: &mut EventContext, y: f32) -> Result<(), RuntimeError> {
        let Some(Active {
            gesture: Gesture::Drag { y: previous },
            travel,
            position,
            ..
        }) = &mut self.active
        else {
            return Ok(());
        };
        let distance = *previous - y;
        if distance != 0.0 {
            let fine = if cx.modifiers().shift { FINE } else { 1.0 };
            let pixel = PIXEL * fine / cx.view_scale();
            let (reached, value) = travel.drag(*position, distance * pixel, pixel)?;
            *previous = y;
            *position = reached;
            self.advance(cx, value, distance > 0.0)?;
        }
        Ok(())
    }

    /// Previews the exact default, as pert-ui's knob does.
    fn preview_default(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let default = self.parameter.spec()?.default_value();
        self.preview(cx, default)
    }

    /// The dial, the largest square that fits.
    fn dial(size: Size) -> Result<Rect, pert_ui::GeometryError> {
        let side = size.width().min(size.height());
        Rect::new(
            (size.width() - side) / 2.0,
            (size.height() - side) / 2.0,
            side,
            side,
        )
    }
}

/// Whether going from one value to the other is going up, or down.
fn leads(from: f32, to: f32, up: bool) -> bool {
    if up { to > from } else { to < from }
}

/// What the parameter answered an edit, or why it takes no more of it, as when another
/// write ended it. That is no failure of the interface.
fn answered<T>(
    edit: &EditSession<f32>,
    answer: Result<T, RuntimeError>,
) -> Result<Result<T, String>, RuntimeError> {
    match answer {
        Ok(answer) => Ok(Ok(answer)),
        Err(error @ RuntimeError::Binding(_)) => Ok(Err(match edit.outcome()? {
            Some(EditOutcome::Rejected(reason)) => reason.to_string(),
            _ => error.to_string(),
        })),
        Err(error) => Err(error),
    }
}

impl Component for ProgressiveKnob {
    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        let diameter = super::dial_diameter(cx.density());
        Ok(Size::new(diameter, diameter)?)
    }

    fn arrange(&self, _: &mut ArrangeContext<'_>, _: Size) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let snapshot = cx.read_paint(&self.parameter.snapshot())?;
        let spec = self.parameter.spec()?;
        let was_editable = self.editable;
        let status = self
            .parameter
            .authority_status()
            .map(|status| cx.read_paint(&status))
            .transpose()?;
        let available = snapshot.available
            && cx.read_paint(&self.parameter.delivery_status())? != DeliveryStatus::Faulted;
        self.read_only = available && !spec.is_editable();
        self.editable = available
            && spec.is_editable()
            && matches!(
                status,
                None | Some(AuthorityStatus::Ready | AuthorityStatus::Resolved { .. })
            );
        self.waiting =
            available && spec.is_editable() && matches!(status, Some(AuthorityStatus::Pending(_)));
        if was_editable && !self.editable {
            // A click before an edit is not half of a double-click after it.
            self.clicks.reset();
        }
        if let Some(AuthorityStatus::Resolved {
            request,
            outcome: EditOutcome::Rejected(reason),
        }) = status
            && self.told.as_ref() != Some(request.token())
        {
            self.told = Some(request.token().clone());
            self.refused = Some(reason.to_string());
        }
        if let Some(active) = &self.active
            && let Some(outcome) = active.edit.outcome()?
        {
            if let EditOutcome::Rejected(reason) = outcome {
                self.refused = Some(reason.to_string());
            }
            self.active = None;
            cx.cancel_input();
        }
        self.hovered = cx.hovered();
        self.value = *snapshot.preview_or_base();
        Ok(())
    }

    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        self.paint_dial(p)
    }

    fn inspect(&self) -> ComponentDetails {
        let mut details = ComponentDetails::default();
        for (name, number) in [
            ("value", self.value),
            ("position", self.scale.position(self.value)),
            // Where the turn begins and ends. The value can lie beyond.
            ("scale_low", self.scale.low as f32),
            ("scale_high", self.scale.high as f32),
        ] {
            details.properties.insert(name.into(), number.into());
        }
        if let Some(reason) = &self.refused {
            details
                .properties
                .insert("edit_error".into(), InspectValue::Text(reason.clone()));
        }
        let spec = self.parameter.spec().ok();
        let bound = |of: fn(&_) -> f32| spec.as_ref().map(of).map(InspectValue::decimal);
        let actions = self.editable.then_some(SemanticAction::SetValue);
        details.semantics = Some(
            Semantics::new(SemanticRole::Slider)
                .name(spec.as_ref().map_or("", |spec| spec.name()))
                .value(SemanticValue::Number {
                    value: InspectValue::decimal(self.value),
                    minimum: bound(ParameterSpec::<f32>::minimum),
                    maximum: bound(ParameterSpec::<f32>::maximum),
                })
                .invalid(self.refused.is_some())
                .enabled_actions(actions)
                .read_only(self.read_only)
                .disabled(!self.focusable()),
        );
        details
    }

    fn focusable(&self) -> bool {
        self.editable || self.read_only || self.waiting
    }

    fn input_reset(&mut self) {
        self.active = None;
        self.clicks.reset();
    }

    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        e: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        self.pointer_gesture(cx, e)
    }

    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        e: KeyEvent,
        k: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        self.dial_key(cx, e, k)
    }

    fn set_number(
        &mut self,
        cx: &mut EventContext,
        number: f64,
    ) -> Result<SetNumberOutcome, RuntimeError> {
        self.set_exact(cx, number)
    }
}

#[cfg(test)]
mod tests;
