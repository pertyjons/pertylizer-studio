use super::*;
use crate::components::drag::EdgeDrag;

pub(super) struct Drag {
    window: PlotAxis,
    range: Option<Range<usize>>,
    cursor: Option<f64>,
    press: Point,
    button: PointerButton,
    gesture: Gesture,
}

enum Gesture {
    Overview(f64),
    Pan,
    Ruler,
    Select {
        anchor: usize,
        edge: usize,
        resize: Option<EdgeDrag>,
    },
}

impl Gesture {
    fn overview(limits: PlotAxis, window: PlotAxis, x: f64) -> Self {
        let (lo, hi) = limits.bounds();
        let (a, b) = window.bounds();
        let offset = lo + x * (hi - lo) - a;
        // Outside the frame a click grabs its center.
        let grab = if (0. ..=b - a).contains(&offset) {
            offset
        } else {
            (b - a) / 2.
        };
        Self::Overview(grab)
    }
}

impl Timeline {
    fn navigate(
        &self,
        before: PlotAxis,
        anchor: f64,
        pan: f64,
        zoom: f64,
    ) -> Result<(), RuntimeError> {
        let (a, b) = before.bounds();
        let frames = (b - a) * self.audio.selection.clip.rate.as_f64();
        let next = before.map(1.)?.navigate(
            self.link.limits(),
            pan,
            zoom.min(frames).max(1e-12),
            anchor,
        )?;
        self.link.set_window(next)?;
        Ok(())
    }
}

impl Scene {
    fn edge(&self, at: Point, size: Size) -> Option<(usize, usize)> {
        let time = self.time.as_ref()?;
        let range = self.range.as_ref()?;
        let (a, b) = self.interval;
        // A handle sits on a boundary but drags the adjacent included frame.
        let first = range.start;
        let last = range.end - 1;
        [(range.start, last, first), (range.end, first, last)]
            .into_iter()
            .filter_map(|(boundary, anchor, edge)| {
                let t = time.audio.seconds(boundary);
                let x = 8. + (size.width() - 16.) * ((t - a) / (b - a)) as f32;
                let distance = (x - at.x()).abs();
                ((a..=b).contains(&t) && distance <= 8.).then_some((distance, (anchor, edge)))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, edge)| edge)
    }

    pub(super) fn time_cursor(&self, at: Point) -> Option<CursorIcon> {
        self.time.as_ref()?;
        let size = self.size.get()?;
        if let Some(drag) = &self.drag {
            return Some(match drag.gesture {
                Gesture::Select { .. } => CursorIcon::ResizeHorizontal,
                _ => CursorIcon::Grabbing,
            });
        }
        if at.y() < self.map_height(size.height()) || at.y() >= size.height() - 22. {
            return Some(CursorIcon::Move);
        }
        self.edge(at, size).map(|_| CursorIcon::ResizeHorizontal)
    }

    pub(super) fn restore(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if let Some(drag) = self.drag.take() {
            cx.release_pointer();
            if let Some(time) = &self.time {
                time.link.set_window(drag.window)?;
                time.range.set(drag.range)?;
                time.link.set_cursor(drag.cursor)?;
            }
        }
        Ok(())
    }

    pub(super) fn time_key(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        let Some(time) = &self.time else {
            return Ok(InputOutcome::Ignored);
        };
        if event.transition == KeyTransition::Released {
            return Ok(InputOutcome::Ignored);
        }
        match keyboard.control_key(event) {
            KeyCode::Escape if self.drag.is_some() => self.restore(cx)?,
            KeyCode::Home if self.drag.is_none() => {
                time.link.set_window(time.link.limits())?;
            }
            key @ (KeyCode::Equal | KeyCode::Minus)
                if self.drag.is_none() && cx.modifiers().primary() =>
            {
                time.navigate(
                    time.link.window().get()?,
                    0.5,
                    0.,
                    if key == KeyCode::Equal { 2. } else { 0.5 },
                )?;
            }
            _ => return Ok(InputOutcome::Ignored),
        }
        Ok(InputOutcome::Handled)
    }

    pub(super) fn time_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
        pos: Point,
        size: Size,
        t: f64,
    ) -> Result<bool, RuntimeError> {
        let Some(time) = &self.time else {
            return Ok(false);
        };
        let width = f64::from(size.width() - 16.);
        let at = time.audio.frame(t);
        let top = self.map_height(size.height());
        let map = pos.y() < top;
        let ruler = pos.y() >= size.height() - 22.;
        let x = f64::from(pos.x() - 8.) / width;
        if self.drag.is_none() {
            let window = time.link.window().get()?;
            match event.kind() {
                PointerKind::Scroll(delta) if cx.modifiers().primary() => {
                    let zoom = (-f64::from(delta.y()) / 200.).clamp(-24., 24.).exp2();
                    time.navigate(window, x, 0., zoom)?;
                }
                PointerKind::Scroll(delta) => {
                    let amount = if delta.x().abs() > delta.y().abs() {
                        delta.x()
                    } else {
                        delta.y()
                    };
                    time.navigate(window, x, f64::from(amount) / width, 1.)?;
                }
                PointerKind::Pinch(amount) => time.navigate(window, x, 0., amount.get().into())?,
                PointerKind::Press(button) => {
                    let gesture = match button {
                        PointerButton::Middle => Gesture::Pan,
                        PointerButton::Primary if map => {
                            Gesture::overview(time.link.limits(), window, x)
                        }
                        PointerButton::Primary if ruler => Gesture::Ruler,
                        PointerButton::Primary if pos.y() >= top + 26. => {
                            let edge = self.edge(pos, size);
                            let (anchor, edge_at) = edge.unwrap_or((at, at));
                            Gesture::Select {
                                anchor,
                                edge: edge_at,
                                resize: edge.map(|_| {
                                    EdgeDrag::new(pos.x() - 8., time.audio.seconds(edge_at))
                                }),
                            }
                        }
                        _ => return Ok(false),
                    };
                    cx.request_focus();
                    cx.capture_pointer()?;
                    self.drag = Some(Drag {
                        window,
                        range: time.range.get()?,
                        cursor: time.link.cursor().get()?,
                        press: pos,
                        button,
                        gesture,
                    });
                }
                PointerKind::Move if !event.is_refresh() && !map && !ruler => {
                    time.link.set_cursor(Some(time.audio.seconds(at)))?;
                    return Ok(false);
                }
                _ => return Ok(map || ruler),
            }
        }
        let Some(drag) = &mut self.drag else {
            return Ok(true);
        };
        let release = event.kind() == PointerKind::Release(drag.button);
        if !release
            && (event.is_refresh()
                || !matches!(event.kind(), PointerKind::Move | PointerKind::Press(_)))
        {
            return Ok(true);
        }
        let anchor = f64::from(drag.press.x() - 8.) / width;
        match drag.gesture {
            Gesture::Overview(grab) => {
                let (lo, hi) = time.link.limits().bounds();
                let (a, b) = drag.window.bounds();
                let left = (lo + x * (hi - lo) - grab).clamp(lo, (hi - (b - a)).max(lo));
                time.link
                    .set_window(PlotAxis::linear(left, (left + (b - a)).min(hi))?)?;
            }
            Gesture::Ruler | Gesture::Pan => {
                let zoom = if matches!(drag.gesture, Gesture::Ruler) {
                    (f64::from(drag.press.y() - pos.y()) / 80.).exp2()
                } else {
                    1.
                };
                time.navigate(drag.window, anchor, anchor - x, zoom)?;
            }
            Gesture::Select {
                anchor,
                edge,
                ref mut resize,
            } => {
                let end = if let Some(axis) = resize {
                    let (lo, hi) = self.interval;
                    let limits = (
                        time.audio.seconds(time.audio.frame(lo)),
                        time.audio.seconds(time.audio.frame(hi)),
                    );
                    time.audio.frame(axis.resize(
                        pos.x() - 8.,
                        size.width() - 16.,
                        cx.modifiers().shift,
                        limits,
                    ))
                } else {
                    at
                };
                if end != edge {
                    time.range
                        .set_changed(Some(anchor.min(end)..anchor.max(end) + 1))?;
                } else if release && resize.is_none() {
                    time.range.set(None)?;
                } else {
                    time.range.set_changed(drag.range.clone())?;
                }
                time.link.set_cursor(Some(time.audio.seconds(end)))?;
            }
        }
        if release {
            self.drag = None;
            cx.release_pointer();
        }
        Ok(true)
    }
}
