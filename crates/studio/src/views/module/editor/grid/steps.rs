//! Draw across the bank locally and publish one ordered vector on release.
use super::super::{Commit, graph, width};
use crate::components::drag::DragAxis;
use crate::document::{Error, app_error};
use pert_ui::IntoElement;
use pert_ui::component::*;
use perty_project::{authoring::revision::ExpectedRevision, sampling::UnitValue};
use std::cell::Cell;

pub(super) fn bank(
    token: &str,
    commit: Commit,
    columns: usize,
    entry: Element,
) -> Result<Element, Error> {
    let values: Vec<UnitValue> = serde_json::from_str(token)?;
    if values.is_empty() {
        return Ok(entry);
    }
    if values.len() > 64 {
        return Ok(pert_ui::Column::new([
            pert_ui::Label::new("Playback limit: 64 steps").key("limit"),
            entry,
        ])
        .key("long-bank"));
    }
    let plot = Steps {
        columns,
        commit,
        values,
        drag: None,
        size: Cell::new(Size::ZERO),
    };
    Ok(
        pert_ui::Column::new([Element::new("step-plot", plot), entry])
            .gap(2)
            .key("step-bank"),
    )
}

struct Steps {
    columns: usize,
    commit: Commit,
    values: Vec<UnitValue>,
    drag: Option<Drag>,
    size: Cell<Size>,
}
struct Drag {
    revision: ExpectedRevision,
    levels: Vec<UnitValue>,
    last: usize,
    height: DragAxis,
}
impl Steps {
    fn draw(&mut self, point: Point, fine: bool) -> Result<(), RuntimeError> {
        let area = graph::area(self.size.get())?;
        let count = self.values.len();
        let stride = area.width() / count as f32;
        let index = (0..count)
            .find(|&i| point.x() < area.x() + (i + 1) as f32 * stride)
            .unwrap_or(count - 1);
        let drag = self.drag.get_or_insert_with(|| {
            let start = if fine {
                self.values[index].as_normalized().as_f32()
            } else {
                (1. - (point.y() - area.y()) / area.height()).clamp(0., 1.)
            };
            Drag {
                revision: self.commit.revision(),
                levels: self.values.clone(),
                last: index,
                height: DragAxis::new(point.y(), start),
            }
        });
        let level = UnitValue::try_from(drag.height.level(point.y(), area.height(), fine))
            .map_err(|e| app_error(e.into()))?;
        if index > drag.last {
            drag.levels[drag.last + 1..=index].fill(level);
        } else if index < drag.last {
            drag.levels[index..drag.last].fill(level);
        } else {
            drag.levels[index] = level;
        }
        drag.last = index;
        Ok(())
    }
}
impl Component for Steps {
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn measure(&self, cx: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(width(cx, self.columns), 112.)?)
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
        let Some(at) = cx.to_local(event.position()) else {
            return Ok(InputOutcome::Ignored);
        };
        match event.kind() {
            PointerKind::Press(PointerButton::Primary) => {
                cx.request_focus();
                cx.capture_pointer()?;
                self.draw(at, cx.modifiers().shift)?;
            }
            PointerKind::Move if !event.is_refresh() && self.drag.is_some() => {
                self.draw(at, cx.modifiers().shift)?
            }
            PointerKind::Release(PointerButton::Primary) if self.drag.is_some() => {
                self.draw(at, cx.modifiers().shift)?;
                cx.release_pointer();
                if let Some(drag) = self.drag.take()
                    && drag.levels != self.values
                {
                    let token =
                        serde_json::to_string(&drag.levels).map_err(|e| app_error(e.into()))?;
                    self.commit
                        .send(vec![("/steps".into(), token)], drag.revision)?;
                }
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
    fn focusable(&self) -> bool {
        true
    }
    fn focus_lost(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.cancel_input(cx);
        Ok(())
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if self.drag.is_some()
            && event.transition == KeyTransition::Pressed
            && keyboard.control_key(event) == KeyCode::Escape
        {
            self.cancel_input(cx);
            return Ok(InputOutcome::Handled);
        }
        Ok(InputOutcome::Ignored)
    }
    fn inspect(&self) -> ComponentDetails {
        let levels = self.drag.as_ref().map_or(&self.values, |d| &d.levels);
        let values = levels
            .iter()
            .map(|v| v.as_normalized().as_f32().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        super::super::details(
            "Step LFO",
            "Drag to draw levels. Escape cancels the gesture.",
            Some(values.clone()),
            &[("levels", values)],
        )
    }
    fn input_reset(&mut self) {
        self.drag = None
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.input_reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }
    fn paint(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let size = painter.size();
        graph::frame(painter, size)?;
        let area = graph::area(size)?;
        let levels = self.drag.as_ref().map_or(&self.values, |d| &d.levels);
        let stride = area.width() / levels.len() as f32;
        let color = painter.color(ColorRole::Primary);
        for (index, value) in levels.iter().enumerate() {
            let h = (area.height() * value.as_normalized().as_f32()).max(1.);
            let x = area.x() + stride * index as f32;
            let y = area.y() + area.height() - h;
            let w = (stride - 2.).max(stride * 0.75);
            painter.fill_line(Rect::new(x, y, w, h)?, color.with_alpha(0.55)?);
            painter.fill_line(Rect::new(x, y, w, h.min(2.))?, color);
        }
        if let Some(d) = &self.drag {
            graph::caption(
                painter,
                &format!(
                    "{} · {:.3}",
                    d.last + 1,
                    d.levels[d.last].as_normalized().as_f32()
                ),
                Point::new(area.x(), 0.)?,
                ColorRole::OnSurface,
            )?;
        }
        Ok(())
    }
}
