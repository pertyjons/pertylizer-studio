//! Pointer gestures on nodes and bends.
use super::*;

impl Mseg {
    pub(super) fn pointer_gesture(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.kind() == PointerKind::Leave {
            // A drag draws its own handle; the hover must not return after it.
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
                let Some(target) = self.hit(at)? else {
                    return Ok(InputOutcome::Ignored);
                };
                let plot = graph::area(self.size.get())?;
                cx.capture_pointer()?;
                let shape = self.shapes[target.index()];
                let value = match target {
                    Target::Node(_) => shape.level.control(),
                    Target::Bend(_) => shape.curve.control(),
                };
                self.drag = Some(Drag {
                    target,
                    time: DragAxis::new(at.x(), 0.),
                    value: DragAxis::new(at.y(), value),
                    origin: self.shapes.clone(),
                    scale: self.scale(&self.shapes, plot),
                    current: self.shapes.clone(),
                    revision: self.commit.revision(),
                });
            }
            PointerKind::Move | PointerKind::Release(PointerButton::Primary)
                if let Some(mut drag) = self.drag.take() =>
            {
                drag.current = self.dragged(&mut drag, at, cx.modifiers().shift)?;
                self.drag = Some(drag);
                if event.kind() == PointerKind::Release(PointerButton::Primary) {
                    self.tip.finish(cx);
                    self.finish()?;
                }
            }
            PointerKind::Move => {
                let hovered = self.hit(at)?;
                if hovered == self.hovered {
                    return Ok(InputOutcome::Ignored);
                }
                self.hovered = hovered;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        if let Some(drag) = &self.drag
            && let Some(text) = Self::readout(Some(drag.target), &drag.current)
        {
            self.tip.show(cx, Point::ZERO, text)?;
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
}
