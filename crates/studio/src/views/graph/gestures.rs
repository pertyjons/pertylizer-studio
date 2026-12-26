//! Pointer capture, drag previews and submission on release.
use super::*;
#[derive(Clone, Copy)]
pub(super) enum Gesture {
    Idle,
    Overview {
        start: Point,
        projection: super::overview::Projection,
        origin: ViewTransform,
        preview: ViewTransform,
    },
    Cable {
        start: Endpoint,
        cursor: Point,
        /// What releasing here would do, or why it would do nothing.
        hint: Option<Result<&'static str, &'static str>>,
    },
    Move {
        tracker: DragTracker,
        id: NodeId,
        start: Point,
        current: Point,
    },
    Pan {
        start: Point,
        preview: ViewTransform,
    },
}

impl<A: Adapter> GraphCanvas<A> {
    pub(super) fn propose_cable(
        &self,
        start: Endpoint,
        end: Endpoint,
    ) -> Result<A::Connection, &'static str> {
        if start.port.direction == end.port.direction {
            return Err("Choose one output and one input");
        }
        let (from, to) = if start.port.direction == PortDirection::Output {
            (start, end)
        } else {
            (end, start)
        };
        self.adapter.connect(from, to)
    }

    pub(super) fn zoom(&mut self, factor: f32, anchor: Point) -> Result<(), RuntimeError> {
        // Saturation is intentional for viewport magnification, never musical data.
        // Fit can show a large graph below the usual range. Stay there or zoom in from it.
        let current = self.view.get().scale().get();
        let scale = ViewScale::new((current * factor).clamp(current.min(0.4), 2.0))?;
        self.zoom_to(scale, anchor)
    }
    pub(super) fn zoom_to(&mut self, scale: ViewScale, anchor: Point) -> Result<(), RuntimeError> {
        let content = self.view.get().invert(anchor)?;
        self.view.set(ViewTransform::new(
            scale,
            Point::new(
                anchor.x() - content.x() * scale.get(),
                anchor.y() - content.y() * scale.get(),
            )?,
        ));
        Ok(())
    }
    pub(super) fn pointer(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let Some(local) = cx.to_local(event.position()) else {
            return Ok(InputOutcome::Ignored);
        };
        if self.overview_input(cx, event, local)? {
            return Ok(InputOutcome::Handled);
        }
        match event.kind() {
            PointerKind::Press(PointerButton::Secondary) => {
                let point = self.view.get().invert(local)?;
                if !matches!(self.gesture, Gesture::Idle) {
                    return Ok(InputOutcome::Handled);
                }
                for node in self.nodes.iter().rev() {
                    if self.rect(node)?.contains(point) {
                        self.adapter
                            .inspect_audio(cx, local, node.id, self.socket_at(local)?)?;
                        return Ok(InputOutcome::Handled);
                    }
                }
                // Test the topmost path first, including traced cables painted last.
                for traced in [true, false] {
                    for cable in self
                        .cables
                        .iter()
                        .rev()
                        .filter(|c| self.highlighted.contains(&c.id) == traced)
                    {
                        let Some(path) = self.cable_path(cable)? else {
                            continue;
                        };
                        for [a, b] in path.array_windows() {
                            let x = local.x().clamp(a.x().min(b.x()), a.x().max(b.x()));
                            let y = local.y().clamp(a.y().min(b.y()), a.y().max(b.y()));
                            if (x - local.x()).hypot(y - local.y()) <= 5. {
                                if self.adapter.inspect_audio(
                                    cx,
                                    local,
                                    cable.from.module,
                                    Some(cable.from),
                                )? {
                                    return Ok(InputOutcome::Handled);
                                }
                                break;
                            }
                        }
                    }
                }
                self.memory.menu_position.set(Some(point));
                return Ok(InputOutcome::Ignored);
            }
            PointerKind::Press(PointerButton::Primary) if matches!(self.gesture, Gesture::Idle) => {
                let point = self.view.get().invert(local)?;
                let mut hit = None;
                let mut title_hit = false;
                for node in self.nodes.iter().rev() {
                    if self.rect(node)?.contains(point) {
                        hit = Some(node.id);
                        let rect = self.rect(node)?;
                        title_hit = point.y() < rect.y() + self.title_height.get()
                            && point.x() < rect.x() + rect.width() - self.title_actions_width.get();
                        break;
                    }
                }
                self.navigation.trace.set(None)?;
                self.navigation
                    .selection
                    .set_active(hit.map(selection_key))?;
                cx.request_focus();
                if let Some(start) = self.socket_at(local)? {
                    cx.capture_pointer()?;
                    self.gesture = Gesture::Cable {
                        start,
                        cursor: local,
                        hint: None,
                    };
                } else if let Some(id) = hit.filter(|_| title_hit) {
                    cx.capture_pointer()?;
                    self.gesture = Gesture::Move {
                        tracker: DragTracker::new(event.position()),
                        id,
                        start: point,
                        current: point,
                    };
                }
            }
            PointerKind::Press(PointerButton::Middle) if matches!(self.gesture, Gesture::Idle) => {
                cx.request_focus();
                cx.capture_pointer()?;
                self.gesture = Gesture::Pan {
                    start: local,
                    preview: self.view.get(),
                };
            }
            PointerKind::Move if !event.is_refresh() => {
                self.gesture = match self.gesture {
                    Gesture::Cable { start, .. } => Gesture::Cable {
                        start,
                        cursor: local,
                        hint: self.socket_at(local)?.map(|end| {
                            self.propose_cable(start, end)
                                .and_then(|cable| self.adapter.hint(&cable))
                        }),
                    },
                    Gesture::Move {
                        id,
                        start,
                        mut tracker,
                        ..
                    } => {
                        if tracker.advance(event.position()) == DragStep::Pending {
                            return Ok(InputOutcome::Handled);
                        }
                        Gesture::Move {
                            id,
                            start,
                            tracker,
                            current: self.view.get().invert(local)?,
                        }
                    }
                    Gesture::Pan { start, .. } => Gesture::Pan {
                        start,
                        preview: ViewTransform::new(
                            self.view.get().scale(),
                            self.view
                                .get()
                                .offset()
                                .offset(local.x() - start.x(), local.y() - start.y())?,
                        ),
                    },
                    Gesture::Idle | Gesture::Overview { .. } => return Ok(InputOutcome::Ignored),
                };
            }
            PointerKind::Release(button) => {
                match self.gesture {
                    Gesture::Cable { start, .. } if button == PointerButton::Primary => {
                        if let Some(end) = self.socket_at(local)?
                            && let Some(submit) = self.memory.submit.borrow().clone()
                        {
                            let proposal = self.propose_cable(start, end);
                            cx.defer(move |ui| submit(ui, proposal))?;
                        }
                    }
                    Gesture::Move {
                        id, start, current, ..
                    } if button == PointerButton::Primary => {
                        if start != current
                            && let Some(node) = self.nodes.iter().find(|node| node.id == id)
                        {
                            self.drop_dragged(node)?;
                            self.remember_session();
                            if let Some(moved) = self.memory.moved.borrow().clone() {
                                cx.defer(move |ui| moved(ui))?;
                            }
                        }
                    }
                    Gesture::Pan { .. } if button == PointerButton::Middle => {
                        self.view.set(self.transform());
                    }
                    _ => return Ok(InputOutcome::Ignored),
                }
                self.gesture = Gesture::Idle;
                cx.release_pointer();
            }
            PointerKind::Scroll(delta) if matches!(self.gesture, Gesture::Idle) => {
                if cx.modifiers().primary() && delta.y() != 0.0 {
                    self.zoom(if delta.y() > 0.0 { 1.0 / 1.1 } else { 1.1 }, local)?;
                } else {
                    let offset = self.view.get().offset();
                    self.view.set(ViewTransform::new(
                        self.view.get().scale(),
                        offset.offset(-delta.x(), -delta.y())?,
                    ));
                }
            }
            PointerKind::Pinch(factor) if matches!(self.gesture, Gesture::Idle) => {
                self.zoom(factor.get(), local)?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        cx.invalidate(Invalidation::Layout);
        Ok(InputOutcome::Handled)
    }
}
