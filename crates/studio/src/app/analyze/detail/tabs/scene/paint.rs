use super::*;
impl Scene {
    pub(super) fn overlay(
        &self,
        p: &mut Painter,
        time: &Timeline,
        width: f32,
        height: f32,
        top: f32,
    ) -> Result<(), DrawError> {
        use pert_ui::ColorRole::{Error, OnSurface, Primary, Warning};
        let body = top + 26.;
        if top > 0. {
            self.overview(p, time, width)?;
        }
        let axis = PlotAxis::linear(self.interval.0, self.interval.1)?.map(width.into())?;
        let digits = if self.interval.1 - self.interval.0 < 0.01 {
            6
        } else {
            3
        };
        for tick in axis.ticks(108.)? {
            let at = axis.pixel(tick)? as f32;
            p.fill_line(
                Rect::new(8. + at, body, 1., height)?,
                p.color(pert_ui::ColorRole::Outline).with_alpha(0.35)?,
            );
            if width - at > 98. {
                p.text(
                    &format!("{tick:.digits$} s"),
                    None,
                    pert_ui::TextStyle::Caption,
                )?
                .paint(
                    p,
                    Point::new(10. + at, body + height + 1.)?,
                    p.color(OnSurface),
                )?;
            }
        }
        let audio = &time.audio;
        let (start, end) = self.interval;
        let x = |t: f64| 8. + width * ((t - start) / (end - start)).clamp(0., 1.) as f32;
        if let Some(range) = &self.range {
            let left = x(audio.seconds(range.start));
            let right = x(audio.seconds(range.end));
            if right > left {
                p.fill_rect(
                    Rect::new(left, body, right - left, height)?,
                    p.color(Primary).with_alpha(0.23)?,
                );
                for t in [audio.seconds(range.start), audio.seconds(range.end)] {
                    if !(start..=end).contains(&t) {
                        continue;
                    }
                    let at = x(t);
                    let handle = (at - 5.).clamp(8., width - 2.);
                    p.fill_rect(
                        Rect::new(handle, body + height / 2. - 8., 10., 16.)?,
                        p.color(Primary),
                    );
                    p.fill_line(
                        Rect::new(handle + 4., body + height / 2. - 5., 2., 10.)?,
                        p.color(pert_ui::ColorRole::OnPrimary),
                    );
                    p.fill_line(Rect::new(at, body, 1., height)?, p.color(Primary));
                }
            }
        }
        if self.waveform.is_some() && !self.delta {
            let faults = &audio.faults;
            let mut first = faults.partition_point(|&(i, _)| audio.seconds(i) < start);
            while let Some(&(i, kind)) = faults.get(first) {
                let t = audio.seconds(i);
                if t >= end {
                    break;
                }
                let at = x(t);
                let role = if kind == Fault::Jump { Warning } else { Error };
                p.fill_line(Rect::new(at, body, 2., height)?, p.color(role));
                // One mark per pixel even on sustained distortion.
                first += faults[first..].partition_point(|&(i, _)| x(audio.seconds(i)) < at + 1.);
            }
        }
        if let Some(t) = self.cursor.filter(|&t| t >= start && t <= end) {
            p.fill_line(Rect::new(x(t), body, 1., height)?, p.color(OnSurface));
            if self.waveform.is_some() {
                let at = audio.frame(t);
                let mut text = audio.reading(at, self.delta);
                if !self.delta {
                    let i = audio.faults.partition_point(|&(frame, _)| frame < at);
                    for &(_, kind) in audio.faults[i..]
                        .iter()
                        .take_while(|&&(frame, _)| frame == at)
                    {
                        text.push_str(match kind {
                            Fault::Jump => " · Jump",
                            Fault::Clip => " · Clipping",
                        });
                    }
                }
                let label = p.text(&text, Some(width), pert_ui::TextStyle::Caption)?;
                p.fill_rect(
                    Rect::new(8., top + 1., width, 24.)?,
                    p.color(pert_ui::ColorRole::SurfaceContainer),
                );
                label.paint(p, Point::new(8., top + 2.)?, p.color(OnSurface))?;
            }
        }
        Ok(())
    }

    fn overview(&self, p: &mut Painter, time: &Timeline, width: f32) -> Result<(), DrawError> {
        use pert_ui::ColorRole::{OnSurface, Primary, SurfaceContainer};
        let audio = &time.audio;
        let (lo, hi) = time.link.limits().bounds();
        let x = |t: f64| 8. + width * ((t - lo) / (hi - lo)) as f32;
        let h = MAP_HEIGHT;
        p.fill_rect(Rect::new(8., 0., width, h)?, p.color(SurfaceContainer));
        let buckets = audio.overview(self.delta);
        let step = width / buckets.len() as f32;
        let y = |v: f32| h / 2. - (h / 2. - 2.) * v.clamp(-1., 1.);
        for (i, bucket) in buckets.iter().enumerate() {
            let top = y(bucket.max.max(0.));
            let bottom = y(bucket.min.min(0.));
            p.fill_rect(
                Rect::new(
                    8. + step * i as f32,
                    top,
                    step.max(1.),
                    (bottom - top).max(1.),
                )?,
                p.color(Primary),
            );
        }
        let span = (x(self.interval.1) - x(self.interval.0)).clamp(2., width);
        let left = x(self.interval.0).min(8. + width - span);
        p.fill_rect(
            Rect::new(left, 0., span, h)?,
            p.color(Primary).with_alpha(0.16)?,
        );
        for at in [left, left + span - 2.] {
            p.fill_line(Rect::new(at, 0., 2., h)?, p.color(OnSurface));
        }
        for y in [0., h - 1.] {
            p.fill_line(Rect::new(left, y, span, 1.)?, p.color(OnSurface));
        }
        if let Some(range) = &self.range {
            let a = x(audio.seconds(range.start));
            let b = x(audio.seconds(range.end));
            p.fill_rect(Rect::new(a, h - 5., (b - a).max(1.), 4.)?, p.color(Primary));
        }
        if let Some(t) = self.cursor {
            p.fill_line(Rect::new(x(t), 1., 1., h - 2.)?, p.color(OnSurface));
        }
        Ok(())
    }
}
