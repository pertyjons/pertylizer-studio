//! Grid and cables below the cards, drag feedback and selection above them.
use super::ports::SignalStyle;
use super::*;

impl<A: Adapter> GraphCanvas<A> {
    pub(super) fn cable_path(&self, cable: &Cable) -> Result<Option<[Point; 4]>, GeometryError> {
        let (from, to) = (cable.from, cable.to);

        let Some(start) = self.endpoint_position(from)? else {
            return Ok(None);
        };
        let Some(end) = self.endpoint_position(to)? else {
            return Ok(None);
        };
        let signal = cable.signal;
        let modulation = matches!(
            signal,
            ports::Signal::Control | ports::Signal::Gate | ports::Signal::Value
        );
        let middle = if modulation {
            end.x() - (SOCKET_INSET + 12.0) * self.child_transform().scale().get()
        } else {
            (start.x() + end.x()) / 2.0
        };
        Ok(Some([
            start,
            Point::new(middle, start.y())?,
            Point::new(middle, end.y())?,
            end,
        ]))
    }
    pub(super) fn background(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let background = painter.color(ColorRole::Background);
        painter.fill_rect(Rect::from_size(painter.size()), background);
        let view = self.child_transform();
        let grid = painter.color(ColorRole::Outline);
        let spacing = GRID_SPACING * view.scale().get();
        let mut x = view.offset().x().rem_euclid(spacing);
        while x < painter.size().width() {
            let mut y = view.offset().y().rem_euclid(spacing);
            while y < painter.size().height() {
                painter.fill_rect(Rect::new(x, y, 1.0, 1.0)?, grid);
                y += spacing;
            }
            x += spacing;
        }
        let highlighted = |c: &Cable| self.highlighted.contains(&c.id);
        // Paint traced cables last so a shared route stays visible.
        for cable in self
            .cables
            .iter()
            .filter(|c| !highlighted(c))
            .chain(self.cables.iter().filter(|c| highlighted(c)))
        {
            let Some(path) = self.cable_path(cable)? else {
                continue;
            };
            let traced = highlighted(cable);
            let signal = cable.signal;
            let color = painter.color(if traced {
                ColorRole::FocusRing
            } else {
                signal.role()
            });
            painter.stroke_polyline(
                &path,
                StrokeStyle::new(Length::new(
                    (if traced { 4.0 } else { signal.weight() }) * view.scale().get(),
                )?),
                color,
            )?;
        }
        Ok(())
    }

    pub(super) fn foreground(&self, painter: &mut Painter) -> Result<(), DrawError> {
        if let Gesture::Cable {
            start,
            cursor,
            hint,
        } = self.gesture
            && let Some(origin) = self.endpoint_position(start)?
        {
            painter.stroke_polyline(
                &[origin, cursor],
                StrokeStyle::new(Length::new(2.5)?),
                painter.color(if matches!(hint, Some(Err(_))) {
                    ColorRole::Error
                } else {
                    ColorRole::FocusRing
                }),
            )?;
            if let Some(result) = hint {
                let (Ok(text) | Err(text)) = result;
                let text = painter.text(text, None, pert_ui::TextStyle::Caption)?;
                let size = text.size();
                let pad_x = painter.metric(MetricRole::TooltipPadding);
                let pad_y = (pad_x * 0.75).max(2.0);
                let box_w = size.width() + 2.0 * pad_x;
                let box_h = size.height() + 2.0 * pad_y;
                let x = (cursor.x() + 10.)
                    .min(painter.size().width() - box_w)
                    .max(0.);
                let y = (cursor.y() - box_h - 4.).max(0.);
                let badge = Rect::new(x, y, box_w, box_h)?;
                let shape = Shape::rounded(Length::new(painter.metric(MetricRole::CornerRadius))?);
                painter.shadow_shape(
                    badge,
                    shape,
                    Shadow::POPUP,
                    painter.color(ColorRole::Shadow),
                );
                let fill = painter
                    .resolve_paint(PaintRole::PopupBackground, badge)
                    .unwrap_or_else(|| painter.color(ColorRole::Surface).into());
                painter.draw_shape(
                    badge,
                    shape,
                    ShapeStyle::fill(fill).with_border(
                        Length::new(painter.metric(MetricRole::BorderWidth))?,
                        painter.color(ColorRole::PanelBorder),
                    ),
                )?;
                text.paint(
                    painter,
                    Point::new(x + pad_x, y + pad_y)?,
                    painter.color(ColorRole::OnSurface),
                )?;
            }
        }
        // The selected card, and the cards its shown route joins.
        let outlined = self
            .nodes
            .iter()
            .filter(|node| self.related.contains(&node.id))
            .map(|node| (node, ColorRole::FocusRing))
            .chain(
                self.nodes
                    .iter()
                    .filter(|node| Some(node.id) == self.selected)
                    .map(|node| (node, ColorRole::Primary)),
            );
        let corner = painter.metric(MetricRole::CornerRadius);
        for (node, role) in outlined {
            let rect = self.rect(node)?;
            let view = self.transform();
            let origin = view.apply(Point::new(rect.x(), rect.y())?)?;
            let rect = Rect::new(
                origin.x(),
                origin.y(),
                rect.width() * view.scale().get(),
                rect.height() * view.scale().get(),
            )?;
            let color = painter.color(role);
            painter.stroke_shape(
                rect,
                Shape::rounded(Length::new(corner * view.scale().get())?),
                Length::new(2.0)?,
                color,
            )?;
        }
        Ok(())
    }
}
