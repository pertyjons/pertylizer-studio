//! Paints the curve and its handles.
use super::*;

impl Envelope {
    pub(super) fn paint_curve(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let size = painter.size();
        graph::frame(painter, size)?;
        let Some(stages) = self.shown() else {
            return Ok(());
        };
        let [start, peak, decayed, held, end] = self.points(stages)?;
        let plot = graph::area(size)?;
        let baseline = plot.y() + plot.height();
        let accent = painter.color(ColorRole::Primary);
        let mut line = vec![start];
        let push_stage = |line: &mut Vec<Point>, from: Point, to: Point, curve: CurveShape| {
            let c = curve.control();
            if c == 0.0 {
                line.push(to);
                return Ok::<(), GeometryError>(());
            }
            for step in 1..=16 {
                let t = step as f32 / 16.0;
                line.push(Point::new(
                    from.x() + (to.x() - from.x()) * t,
                    from.y() + (to.y() - from.y()) * shape_progress(t, c),
                )?);
            }
            Ok(())
        };
        push_stage(&mut line, start, peak, stages.curves[0])?;
        push_stage(&mut line, peak, decayed, stages.curves[1])?;
        line.push(held);
        push_stage(&mut line, held, end, stages.curves[2])?;
        graph::curve(painter, &line, baseline, accent)?;

        let dragged = self.drag.as_ref().map(|drag| drag.target);
        let active = dragged.or(self.hovered);
        let outline = StrokeStyle::new(Length::new(1.5)?);
        for (index, center) in self.bends(stages)?.into_iter().enumerate() {
            let radius = if active == Some(Target::Bend(index)) {
                5.0
            } else {
                3.5
            };
            painter.stroke_path(
                &pert_ui::Path::circle(center, Length::new(radius)?).map_err(DrawError::from)?,
                outline,
                accent.with_alpha(0.8)?,
            )?;
        }
        for (handle, center) in HANDLES.iter().zip(self.handles(stages)?) {
            let target = Some(Target::Handle(*handle));
            graph::handle(painter, center, accent, active == target, dragged == target)?;
        }
        let factor = self.scale_factor.map_or(1.0, Native::control);
        let effective = stages.timed() * factor;
        let total =
            Seconds::new(effective).map_or_else(|_| format!("{effective} s"), graph::seconds);
        let total_caption = if (factor - 1.0).abs() > 1e-4 {
            format!("A+D+R {total} ({factor:.2}×)")
        } else {
            format!("A+D+R {total}")
        };
        graph::caption(
            painter,
            &total_caption,
            Point::new(size.width(), 2.0)?,
            ColorRole::Muted,
        )?;
        if self.drag.is_none()
            && let Some(target) = active
        {
            let text = Self::readout(target, stages);
            graph::caption(painter, &text, Point::new(4.0, 2.0)?, ColorRole::OnSurface)?;
        }
        Ok(())
    }
}
