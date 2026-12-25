//! Paints the curve and its handles.
use super::*;

impl Mseg {
    pub(super) fn paint_curve(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let size = painter.size();
        graph::frame(painter, size)?;
        let plot = graph::area(size)?;
        let shapes = self.shown();
        let nodes = self.nodes(shapes)?;
        let accent = painter.color(ColorRole::Primary);
        let (sustain, looped) = self.marks;
        if let Some((start, end)) = looped
            && let (Some(from), Some(to)) =
                (nodes.get(position(start)), nodes.get(position(end) + 1))
        {
            painter.fill_rect(
                Rect::new(
                    from.x(),
                    plot.y(),
                    (to.x() - from.x()).max(1.0),
                    plot.height(),
                )?,
                accent.with_alpha(0.08)?,
            );
            graph::caption(
                painter,
                "Loop",
                Point::new(from.x() + 3.0, plot.y())?,
                ColorRole::Muted,
            )?;
        }
        let mut line = vec![nodes[0]];
        for (pair, shape) in nodes.windows(2).zip(shapes) {
            let (from, to) = (pair[0], pair[1]);
            for step in 1..=16 {
                let t = step as f32 / 16.0;
                line.push(Point::new(
                    from.x() + (to.x() - from.x()) * t,
                    from.y() + (to.y() - from.y()) * bend(shape.curve.control(), t),
                )?);
            }
        }
        graph::curve(painter, &line, plot.y() + plot.height(), accent)?;
        if let Some(node) = sustain.and_then(|slot| nodes.get(position(slot) + 1)) {
            painter.fill_line(
                Rect::new(node.x() - 0.75, plot.y(), 1.5, plot.height())?,
                painter.color(ColorRole::Warning),
            );
            graph::caption(
                painter,
                "S",
                Point::new(node.x() - 12.0, plot.y())?,
                ColorRole::Warning,
            )?;
        }
        let active = self.drag.as_ref().map(|drag| drag.target).or(self.hovered);
        let dragging = self.drag.as_ref().map(|drag| drag.target);
        let outline = StrokeStyle::new(Length::new(1.5)?);
        for (index, center) in self.bends(shapes, &nodes)?.into_iter().enumerate() {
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
        for (index, center) in nodes.iter().skip(1).enumerate() {
            let target = Some(Target::Node(index));
            graph::handle(
                painter,
                *center,
                accent,
                active == target,
                dragging == target,
            )?;
        }
        let total: f32 = shapes
            .iter()
            .take(self.active())
            .map(|s| s.time.control())
            .sum();
        graph::caption(
            painter,
            &Seconds::new(total).map_or_else(|_| format!("{total} s"), graph::seconds),
            Point::new(size.width(), 0.0)?,
            ColorRole::Muted,
        )?;
        if self.drag.is_none()
            && let Some(text) = Self::readout(active, shapes)
        {
            graph::caption(painter, &text, Point::new(4.0, 0.0)?, ColorRole::OnSurface)?;
        }
        Ok(())
    }
}
