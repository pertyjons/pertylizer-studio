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
            if b > 0. && a < w {
                rect(
                    p,
                    a.max(0.),
                    HEADER + 5.,
                    b.min(w) - a.max(0.),
                    3.,
                    Warning,
                    1.,
                )?;
                for x in [a, b].into_iter().filter(|x| (0. ..=w).contains(x)) {
                    let x = (x - 1.).clamp(0., w - 2.);
                    let mut y = HEADER + 5.;
                    while y < bottom - 4. {
                        rect(p, x, y, 2., (bottom - y - 4.).min(7.), Warning, 1.)?;
                        y += 12.;
                    }
                }
                text(p, "Loop", w - 50., MAP + 4., Warning)?;
            }
        }
        Ok(())
    }
}
