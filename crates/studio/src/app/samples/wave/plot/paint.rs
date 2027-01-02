use super::*;
impl Wave {
    pub(super) fn overlay(&self, p: &mut Painter) -> Result<(), DrawError> {
        use ColorRole::{Error, OnSurface, Outline, Primary, SurfaceContainer, Warning};
        let w = p.size().width();
        let h = p.size().height() - HEADER - RULER;
        if h < 16. || w < 50. {
            return Ok(());
        }
        let ms = |f: SampleFrame| {
            f.as_u64() as f64 * 1000. / self.shape.rate().as_device_rate().as_f64()
        };
        let text = |p: &mut Painter, s: &str, x: f32, y: f32, role| -> Result<(), DrawError> {
            p.text(s, Some((w - x).max(0.)), TextStyle::Caption)?
                .paint(p, Point::new(x, y)?, p.color(role))?;
            Ok(())
        };
        let rect = |p: &mut Painter, x, y, width, height, role, alpha| -> Result<(), DrawError> {
            p.fill_rect(
                Rect::new(x, y, width, height)?,
                p.color(role).with_alpha(alpha)?,
            );
            Ok(())
        };
        let bottom = HEADER + h;
        let scale = w / self.state.full.length().as_u64() as f32;
        let width = (self.window.length().as_u64() as f32 * scale).clamp(2., w);
        let origin = (self.window.start().as_u64() as f32 * scale).min(w - width);
        rect(p, 0., 0., w, MAP, SurfaceContainer, 0.23)?;
        rect(p, origin, 0., width, MAP, Primary, 0.12)?;
        for x in [origin, origin + width - 2.] {
            rect(p, x, 0., 2., MAP, OnSurface, 0.9)?;
        }
        for y in [0., MAP - 1.] {
            rect(p, origin, y, width, 1., OnSurface, 0.9)?;
        }
        if let Some(r) = self.selection {
            rect(
                p,
                r.start().as_u64() as f32 * scale,
                MAP - 4.,
                r.length().as_u64() as f32 * scale,
                3.,
                Primary,
                1.,
            )?;
        }
        let axis =
            PlotAxis::linear(ms(self.window.start()), ms(self.window.end()))?.map(f64::from(w))?;
        let digits = if ms(self.window.end()) - ms(self.window.start()) < 1. {
            4
        } else {
            2
        };
        for time in axis.ticks(100.)? {
            let x = axis.pixel(time)? as f32;
            rect(p, x, HEADER, 1., h, Outline, 0.28)?;
            if w - x > 92. {
                text(
                    p,
                    &format!("{time:.digits$} ms"),
                    x + 4.,
                    bottom + 4.,
                    OnSurface,
                )?;
            }
        }
        rect(p, 0., HEADER + h / 2., w, 1., Outline, 0.6)?;
        if let Some(r) = self.selection {
            let start = ms(r.start());
            let end = ms(r.end());
            text(
                p,
                &format!(
                    "Start  {start:.2} ms      End  {end:.2} ms      Length  {:.2} ms",
                    end - start
                ),
                6.,
                MAP + 4.,
                OnSurface,
            )?;
            let a = self.x(r.start(), w);
            let b = self.x(r.end(), w);
            let left = a.clamp(0., w);
            let right = b.clamp(0., w);
            for (x, width) in [(0., left), (right, w - right)] {
                if width > 0. {
                    rect(p, x, HEADER, width, h, SurfaceContainer, 0.48)?;
                }
            }
            if right > left {
                rect(p, left, HEADER, right - left, h, Primary, 0.19)?;
                for y in [HEADER, bottom - 2.] {
                    rect(p, left, y, right - left, 2., Primary, 1.)?;
                }
            }
            for x in [a, b].into_iter().filter(|x| (0. ..=w).contains(x)) {
                let handle = (x - 5.).clamp(0., w - 10.);
                rect(p, (x - 1.).clamp(0., w - 2.), HEADER, 2., h, Primary, 1.)?;
                rect(p, handle, HEADER + h / 2. - 8., 10., 16., Primary, 1.)?;
                rect(
                    p,
                    handle + 4.,
                    HEADER + h / 2. - 5.,
                    2.,
                    10.,
                    ColorRole::OnPrimary,
                    1.,
                )?;
            }
        } else {
            text(
                p,
                &format!(
                    "Invalid selection · enter whole frames with 0 ≤ Start < End ≤ {}",
                    self.shape.frames().as_u64()
                ),
                6.,
                MAP + 4.,
                Error,
            )?;
        }
        if let Some(repeat) = self.repeat {
            let a = self.x(repeat.start(), w);
            let b = self.x(repeat.end(), w);
            let label = if self.previewing_loop {
                "Loop playing"
            } else {
                "Loop"
            };
            if w > 550. {
                text(p, label, w - 96., MAP + 4., Warning)?;
            }
            // The overview always shows both endpoints, even when zoomed in.
            let start = repeat.start().as_u64() as f32 * scale;
            let end = repeat.end().as_u64() as f32 * scale;
            rect(p, start, 2., end - start, 3., Warning, 1.)?;
            for x in [start, end] {
                rect(p, (x - 1.).clamp(0., w - 2.), 2., 2., MAP - 7., Warning, 1.)?;
            }
            if b > 0. && a < w {
                let left = a.max(0.);
                let span = b.min(w) - left;
                rect(p, left, HEADER + 4., span, 3., Warning, 1.)?;
                rect(p, left, bottom, span, 3., Warning, 1.)?;
                for (x, direction) in [(a, 1.), (b, -1.)] {
                    if !(0. ..=w).contains(&x) {
                        continue;
                    }
                    // Inward flags keep full-width loops visible at the edges.
                    let line = (x - 1.5).clamp(0., w - 3.);
                    rect(p, line, HEADER, 3., h + 5., Warning, 1.)?;
                    let flag = if direction > 0. { x } else { x - 12. };
                    rect(
                        p,
                        flag.clamp(0., w - 12.),
                        HEADER + 4.,
                        12.,
                        9.,
                        Warning,
                        1.,
                    )?;
                    rect(p, flag.clamp(0., w - 12.), bottom, 12., 6., Warning, 1.)?;
                }
            }
        }
        if let Some(draft) = &self.slice_draft {
            for (idx, &boundary) in draft.markers.boundaries().iter().enumerate() {
                let selected = draft.selected == Some(idx);
                let role = if selected { Primary } else { Warning };
                let overview_x = (boundary.as_u64() as f32 * scale).clamp(0., w - 2.);
                rect(p, overview_x, 0., 2., MAP, role, 0.85)?;
                if boundary >= self.window.start() && boundary <= self.window.end() {
                    let x = self.x(boundary, w).clamp(0., w - 2.);
                    rect(p, x, HEADER, if selected { 2. } else { 1.5 }, h, role, 0.95)?;
                    let tab = (x - 5.).clamp(0., w - 10.);
                    rect(p, tab, HEADER, 10., 10., role, 1.)?;
                }
            }
        }
        if let Some(at) = self.head {
            let overview = (at.as_u64() as f32 * scale).clamp(0., w - 2.);
            rect(p, overview, 0., 2., MAP, OnSurface, 1.)?;
            if at >= self.window.start() && at < self.window.end() {
                let x = self.x(at, w).clamp(0., w - 2.);
                rect(p, x, HEADER, 2., h, OnSurface, 1.)?;
                rect(p, (x - 3.).clamp(0., w - 8.), HEADER, 8., 4., OnSurface, 1.)?;
            }
        }
        Ok(())
    }
}
