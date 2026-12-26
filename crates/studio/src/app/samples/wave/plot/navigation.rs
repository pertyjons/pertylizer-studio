//! Navigation is in source frames. The overview always spans the complete asset.
use super::*;

#[derive(Clone, Copy)]
enum Gesture {
    Overview { grab: f64 },
    Pan,
    Ruler,
}

#[derive(Clone, Copy)]
pub(super) struct Navigation {
    pub(super) before: SampleRegion,
    press: Point,
    gesture: Gesture,
    button: PointerButton,
}

/// Retain fractional progress between high-resolution wheel and pinch events.
pub(super) struct Continuous {
    start: f64,
    length: f64,
    published: SampleRegion,
}

impl Wave {
    fn scroll(&mut self, anchor: f64, delta: f64, factor: f64) -> Result<(), RuntimeError> {
        let full = self.state.full.length().as_u64() as f64;
        let old = self
            .continuous
            .take()
            .filter(|v| v.published == self.window)
            .unwrap_or(Continuous {
                start: self.window.start().as_u64() as f64,
                length: self.window.length().as_u64() as f64,
                published: self.window,
            });
        let length = (old.length / factor).clamp(1., full);
        let start =
            (old.start + anchor * (old.length - length) - delta * length).clamp(0., full - length);
        let first = start.round() as u64;
        let end = (first + length.round() as u64).min(self.state.full.end().as_u64());
        let published = SampleRegion::new(SampleFrame::new(first), SampleFrame::new(end))
            .map_err(|e| app_error(e.into()))?;
        self.state.view(published).map_err(app_error)?;
        self.continuous = Some(Continuous {
            start,
            length,
            published,
        });
        Ok(())
    }

    // Keep the frame under the initial pointer fixed when zooming. Navigation
    // saturates at the sample bounds and a single visible frame.
    pub(super) fn navigate(
        &self,
        window: SampleRegion,
        anchor: f64,
        delta: f64,
        factor: f64,
    ) -> Result<(), RuntimeError> {
        let full = self.state.full.length().as_u64();
        let before = window.length().as_u64() as f64;
        let length = (before / factor).round().clamp(1., full as f64) as u64;
        let start = window.start().as_u64() as f64 + anchor * (before - length as f64)
            - delta * length as f64;
        let first = start.round().clamp(0., (full - length) as f64) as u64;
        let next = SampleRegion::new(SampleFrame::new(first), SampleFrame::new(first + length))
            .map_err(|e| app_error(e.into()))?;
        self.state.view(next).map_err(app_error)
    }

    pub(super) fn navigate_pointer(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
        at: Point,
        size: Size,
    ) -> Result<bool, RuntimeError> {
        let relative = |x: f32| f64::from(x) / f64::from(size.width());
        let x = relative(at.x());
        let full = self.state.full.length().as_u64() as f64;
        if let Some(nav) = self.navigation {
            let release = event.kind() == PointerKind::Release(nav.button);
            if release || event.kind() == PointerKind::Move && !event.is_refresh() {
                let anchor = relative(nav.press.x());
                match nav.gesture {
                    Gesture::Overview { grab } => {
                        let delta = (nav.before.start().as_u64() as f64 + grab - x * full)
                            / nav.before.length().as_u64() as f64;
                        self.navigate(nav.before, 0., delta, 1.)?;
                    }
                    Gesture::Pan => self.navigate(nav.before, anchor, x - anchor, 1.)?,
                    Gesture::Ruler => {
                        let zoom = (f64::from(nav.press.y() - at.y()) / 80.).exp2();
                        self.navigate(nav.before, anchor, x - anchor, zoom)?;
                    }
                }
            }
            if release {
                self.navigation = None;
                cx.release_pointer();
            }
            return Ok(true);
        }
        match event.kind() {
            PointerKind::Press(button) => {
                self.continuous = None;
                let gesture = match button {
                    PointerButton::Primary if at.y() < MAP => {
                        let start = self.window.start().as_u64() as f64;
                        let length = self.window.length().as_u64() as f64;
                        let offset = x * full - start;
                        let grab = if (0. ..=length).contains(&offset) {
                            offset
                        } else {
                            length / 2.
                        };
                        self.navigate(self.window, 0., (grab - offset) / length, 1.)?;
                        Gesture::Overview { grab }
                    }
                    PointerButton::Primary if at.y() >= size.height() - RULER => Gesture::Ruler,
                    PointerButton::Middle => Gesture::Pan,
                    _ => return Ok(false),
                };
                cx.request_focus();
                cx.capture_pointer()?;
                self.navigation = Some(Navigation {
                    before: self.window,
                    press: at,
                    gesture,
                    button,
                });
            }
            PointerKind::Pinch(factor) => self.scroll(x, 0., f64::from(factor.get()))?,
            PointerKind::Scroll(delta) if cx.modifiers().primary() => {
                self.scroll(x, 0., (-f64::from(delta.y()) / 200.).exp2())?
            }
            PointerKind::Scroll(delta) if delta.x().abs() > delta.y().abs() => {
                self.scroll(x, -relative(delta.x()), 1.)?
            }
            PointerKind::Scroll(delta) if cx.modifiers().shift => {
                self.scroll(x, -relative(delta.y()), 1.)?
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
