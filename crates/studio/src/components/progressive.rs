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
use super::decimal;
use pert_ui::{
    ColorRole, LineCap, MetricRole, SemanticAction, StrokeStyle,
    component::*,
    parameter::{
        AuthorityStatus, DeliveryStatus, EditOutcome, EditSession, Parameter, ParameterSpec,
    },
};
pub(crate) use scale::LogScale;

/// The share of the turn one arrow press, wheel step or Shift-free drag
/// pixel ratio moves, as on pert-ui's knob.
const STEP: f32 = 0.01;
const FINE: f32 = 0.1;
/// pert-ui's knob scale: 270 degrees, open at the bottom.
const START_DEGREES: f32 = 135.0;
const SWEEP_DEGREES: f32 = 270.0;
/// Segments drawn along the track, so its width can grow smoothly.
const SEGMENTS: u16 = 48;

#[derive(Clone, Copy, PartialEq)]
enum Gesture {
    Drag { y: f32, moved: bool },
    Key(KeyCode),
}

struct Active {
    edit: EditSession<f32>,
    gesture: Gesture,
    /// The position the gesture has reached, kept apart from the value so
    /// that small movements accumulate instead of rounding away.
    position: f32,
    /// Where the gesture began, so that returning there restores the exact
    /// value rather than its round trip through the scale.
    start: (f32, f32),
}

impl Active {
    /// The scale's ends, widened to include a start outside them, so a drag
    /// from a typed value never jumps to the scale.
    fn bounds(&self) -> (f32, f32) {
        (self.start.0.min(0.0), self.start.0.max(1.0))
    }
}

pub(crate) struct ProgressiveKnob {
    parameter: Parameter<f32>,
    scale: LogScale,
    value: f32,
    editable: bool,
    read_only: bool,
    hovered: bool,
    active: Option<Active>,
    clicks: ClickCounter,

    refused: Option<String>,
}

impl ProgressiveKnob {
    pub fn new(parameter: Parameter<f32>, scale: LogScale) -> Self {
        Self {
            parameter,
            scale,
            value: 0.0,
            editable: false,
            read_only: false,
            hovered: false,
            active: None,
            clicks: ClickCounter::new(),

            refused: None,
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
        let position = self.scale.position(snapshot.base);
        self.active = Some(Active {
            edit,
            gesture,
            position,
            start: (position, snapshot.base),
        });
        Ok(true)
    }

    /// Previews the value at a position, kept within the gesture's bounds.
    fn reach(&mut self, position: f32) -> Result<(), RuntimeError> {
        if let Some(active) = &mut self.active {
            let (low, high) = active.bounds();
            let position = position.clamp(low, high);
            active.position = position;
            let value = if position == active.start.0 {
                active.start.1
            } else {
                self.scale.value(position)
            };
            active.edit.update(value)?;
        }
        Ok(())
    }

    /// Previews an exact value, such as the default.
    fn reach_value(&mut self, value: f32) -> Result<(), RuntimeError> {
        if let Some(active) = &mut self.active {
            active.position = self.scale.position(value);
            active.edit.update(value)?;
        }
        Ok(())
    }

    fn finish(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if let Some(active) = self.active.take() {
            let value = self.shown()?;
            if let EditOutcome::Rejected(reason) = active.edit.commit(value)? {
                self.refused = Some(reason.to_string());
            }
        }
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut EventContext) {
        // Dropping the session cancels the edit and restores the value.
        self.active = None;
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }

    fn move_to(&mut self, cx: &EventContext, y: f32) -> Result<(), RuntimeError> {
        let Some(Active {
            gesture: Gesture::Drag { y: previous, .. },
            position,
            ..
        }) = self.active
        else {
            return Ok(());
        };
        let delta = (previous - y) / cx.view_scale() / 200.0;
        if delta != 0.0 {
            let fine = if cx.modifiers().shift { FINE } else { 1.0 };
            self.reach(position + delta * fine)?;
            if let Some(active) = &mut self.active {
                active.gesture = Gesture::Drag { y, moved: true };
            }
            self.clicks.reset();
        }
        Ok(())
    }

    fn default_value(&self) -> Result<f32, RuntimeError> {
        Ok(self.parameter.spec()?.default_value())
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
        if let Some(AuthorityStatus::Resolved {
            outcome: EditOutcome::Rejected(reason),
            ..
        }) = status
        {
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
        details
            .properties
            .insert("value".into(), InspectValue::Number(decimal(self.value)));
        details.properties.insert(
            "position".into(),
            InspectValue::Number(decimal(self.scale.position(self.value))),
        );
        if let Some(reason) = &self.refused {
            details
                .properties
                .insert("edit_error".into(), InspectValue::Text(reason.clone()));
        }
        // Where the turn begins and ends. The value can lie beyond.
        for (name, end) in [
            ("scale_low", self.scale.low),
            ("scale_high", self.scale.high),
        ] {
            details
                .properties
                .insert(name.into(), InspectValue::Number(decimal(end as f32)));
        }
        let spec = self.parameter.spec().ok();
        let bound = |of: fn(&ParameterSpec<f32>) -> f32| spec.as_ref().map(|s| decimal(of(s)));
        let actions = self.editable.then_some(SemanticAction::SetValue);
        details.semantics = Some(
            Semantics::new(SemanticRole::Slider)
                .name(spec.as_ref().map_or("", |spec| spec.name()))
                .value(SemanticValue::Number {
                    value: decimal(self.value),
                    minimum: bound(|spec| spec.minimum()),
                    maximum: bound(|spec| spec.maximum()),
                })
                .invalid(self.refused.is_some())
                .enabled_actions(actions)
                .read_only(self.read_only)
                .disabled(!self.editable && !self.read_only),
        );
        details
    }

    fn focusable(&self) -> bool {
        self.editable || self.read_only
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

#[derive(Clone, Copy)]
enum Target {
    At(f32),
    By(f32),
    Default,
}

#[cfg(test)]
mod tests;
