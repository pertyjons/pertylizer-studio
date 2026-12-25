//! Pointer gestures on stages and bends.
use super::*;

impl Envelope {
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
                let Some(stages) = self.stages else {
                    return Ok(InputOutcome::Ignored);
                };
                let Some(target) = self.hit(stages, at)? else {
                    return Ok(InputOutcome::Ignored);
                };
                let plot = graph::area(self.size.get())?;
                cx.capture_pointer()?;
                self.drag = Some(Drag {
                    target,
                    start: at,
                    origin: stages,
                    scale: self.scale(stages, plot),
                    current: stages,
                    revision: self.commit.revision(),
                });
            }
            PointerKind::Move => {
                if let Some(drag) = &self.drag {
                    let current = self.dragged(drag, at)?;
                    if let Some(drag) = &mut self.drag {
                        drag.current = current;
                    }
                } else if let Some(stages) = self.stages {
                    let hovered = self.hit(stages, at)?;
                    if hovered == self.hovered {
                        return Ok(InputOutcome::Ignored);
                    }
                    self.hovered = hovered;
                }
            }
            PointerKind::Release(PointerButton::Primary) if self.drag.is_some() => {
                self.tip.finish(cx);
                self.finish()?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        if let Some(drag) = &self.drag {
            self.tip
                .show(cx, Point::ZERO, Self::readout(drag.target, drag.current))?;
        }
        cx.invalidate(Invalidation::Paint);
        Ok(InputOutcome::Handled)
    }
}
