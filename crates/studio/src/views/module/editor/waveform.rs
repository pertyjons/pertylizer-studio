//! A row of buttons, one per waveform, each drawing its shape.
use super::{Commit, Fields, Slot};
use pert_ui::ChoiceId;
use pert_ui::GeometryError;
use pert_ui::component::*;
use pert_ui::parameter::ChoiceOption;
use std::cell::Cell;

pub(super) const HELP: &str = "Click a shape to select it, or use the arrow keys. \
The tree lists every waveform with its description.";

const BUTTON: [f32; 2] = [40.0, 30.0];
const GAP: f32 = 6.0;
const CAPTION: f32 = 18.0;

pub(super) struct Waveform {
    slot: Slot<ChoiceId>,
    commit: Commit,
    options: Vec<ChoiceOption>,
    selected: Option<ChoiceId>,
    hovered: Option<usize>,
    size: Cell<Size>,
}

/// One period of a shape, from -1 to 1 at x in 0..1.
fn sample(shape: &str, x: f32) -> Option<f32> {
    let tau = std::f32::consts::TAU;
    let hash = |x: f32| ((x * 12.9898).sin() * 43_758.547).fract().abs() * 2.0 - 1.0;
    Some(match shape {
        "Sine" => (tau * x).sin(),
        "Triangle" => {
            if x < 0.5 {
                4.0 * x - 1.0
            } else {
                3.0 - 4.0 * x
            }
        }
        "Sawtooth" => 2.0 * x - 1.0,
        "Square" => {
            if x < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        "Pulse" | "Pulse25" => {
            if x < 0.25 {
                1.0
            } else {
                -1.0
            }
        }
        "DsfSaw" => {
            (1..=6)
                .map(|k| (tau * x * k as f32).sin() / k as f32)
                .sum::<f32>()
                * 0.64
        }
        "SampleAndHold" => hash((x * 6.0).floor() + 1.0) * 0.8,
        "SmoothRandom" => {
            let step = x * 4.0;
            let (a, b) = (hash(step.floor() + 1.0), hash(step.floor() + 2.0));
            let t = step.fract();
            (a + (b - a) * t * t * (3.0 - 2.0 * t)) * 0.8
        }
        _ => return None,
    })
}

/// A choice's native name: its JSON token without quotes.
fn shape(id: &ChoiceId) -> &str {
    id.as_str().trim_matches('"')
}

impl Waveform {
    pub fn new(fields: &Fields<'_>, commit: Commit) -> Option<Self> {
        let slot = fields.choice("waveform")?;
        let options = slot.bound.parameter.spec().ok()?.options().to_vec();
        // Only a set the editor can draw; an unfamiliar value keeps the list.
        options
            .iter()
            .all(|option| sample(shape(option.id()), 0.0).is_some())
            .then_some(Self {
                slot,
                commit,
                options,
                selected: None,
                hovered: None,
                size: Cell::new(Size::ZERO),
            })
    }

    fn button(&self, index: usize) -> Result<Rect, GeometryError> {
        Rect::new(index as f32 * (BUTTON[0] + GAP), 0.0, BUTTON[0], BUTTON[1])
    }

    fn index_at(&self, at: Point) -> Option<usize> {
        (0..self.options.len())
            .find(|index| self.button(*index).is_ok_and(|rect| rect.contains(at)))
    }

    fn select(&self, index: usize) -> Result<(), RuntimeError> {
        let Some(option) = self.options.get(index) else {
            return Ok(());
        };
        if self.selected.as_ref() == Some(option.id()) {
            return Ok(());
        }
        self.commit
            .send(vec![self.slot.write(option.id())?], self.commit.revision())
    }

    fn position(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.options
            .iter()
            .position(|option| option.id() == selected)
    }
}

impl Component for Waveform {
    fn take_children(&mut self) -> Vec<Element> {
        Vec::new()
    }

    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.selected = Some(self.slot.read(cx)?);
        Ok(())
    }

    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        let count = self.options.len() as f32;
        Ok(Size::new(
            count * BUTTON[0] + (count - 1.0).max(0.0) * GAP,
            BUTTON[1] + CAPTION,
        )?)
    }

    fn arrange(&self, _: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.size.set(size);
        Ok(())
    }

    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.kind() == PointerKind::Leave {
            if self.hovered.take().is_some() {
                cx.invalidate(Invalidation::Paint);
            }
            return Ok(InputOutcome::Ignored);
        }
        let Some(at) = cx.to_local(event.position()) else {
            return Ok(InputOutcome::Ignored);
        };
        match event.kind() {
            PointerKind::Press(PointerButton::Primary) => {
                let Some(index) = self.index_at(at) else {
                    return Ok(InputOutcome::Ignored);
                };
                cx.request_focus();
                self.select(index)?;
            }
            PointerKind::Move => {
                let hovered = self.index_at(at);
                if hovered == self.hovered {
                    return Ok(InputOutcome::Ignored);
                }
                self.hovered = hovered;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.transition != KeyTransition::Pressed {
            return Ok(InputOutcome::Ignored);
        }
        let Some(position) = self.position() else {
            return Ok(InputOutcome::Ignored);
        };
        let next = match keyboard.control_key(event) {
            KeyCode::ArrowLeft => position.checked_sub(1),
            KeyCode::ArrowRight => Some(position + 1).filter(|next| *next < self.options.len()),
            _ => return Ok(InputOutcome::Ignored),
        };
        if let Some(next) = next {
            self.select(next)?;
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }

    fn paint(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let accent = painter.color(ColorRole::Primary);
        let surface = painter.color(ColorRole::SurfaceContainer);
        let outline = painter.color(ColorRole::Outline);
        let quiet = painter.color(ColorRole::Muted);
        let button_shape = Shape::rounded(Length::new(painter.metric(MetricRole::CornerRadius))?);
        let border = Length::new(painter.metric(MetricRole::BorderWidth))?;
        let selected = self.position();
        let focused = painter.focus_within();
        for (index, option) in self.options.iter().enumerate() {
            let rect = self.button(index)?;
            let active = selected == Some(index);
            let hovered = self.hovered == Some(index);
            let fill = if active {
                accent.with_alpha(0.25)?
            } else if hovered {
                surface.mix(accent, 0.1)?
            } else {
                surface
            };
            painter.draw_shape(
                rect,
                button_shape,
                ShapeStyle::fill(fill).with_border(border, if active { accent } else { outline }),
            )?;
            let mut points = Vec::with_capacity(33);
            for step in 0..=32 {
                let x = step as f32 / 32.0;
                let y = sample(shape(option.id()), x).unwrap_or(0.0);
                points.push(Point::new(
                    rect.x() + 4.0 + x * (rect.width() - 8.0),
                    rect.y() + rect.height() / 2.0 - y * (rect.height() - 8.0) * 0.45,
                )?);
            }
            painter.stroke_polyline(
                &points,
                StrokeStyle::new(Length::new(1.5)?),
                if active { accent } else { quiet },
            )?;
            if focused && (active || (selected.is_none() && index == 0)) {
                painter.focus_ring(rect, button_shape)?;
            }
        }
        let named = self
            .hovered
            .or(selected)
            .and_then(|index| self.options.get(index));
        if let Some(option) = named {
            let text = painter.text(option.label(), None, pert_ui::TextStyle::Caption)?;
            text.paint(painter, Point::new(0.0, BUTTON[1] + 2.0)?, quiet)?;
        }
        Ok(())
    }

    fn inspect(&self) -> ComponentDetails {
        let label = |index: Option<usize>| {
            index
                .and_then(|index| self.options.get(index))
                .map(|option| option.label().to_owned())
                .unwrap_or_default()
        };
        let selected = label(self.position());
        super::details(
            "Waveform",
            HELP,
            Some(selected.clone()),
            &[
                ("selected", selected),
                ("caption", label(self.hovered.or(self.position()))),
            ],
        )
    }
}
