//! Paints the card, its title and sockets.
use super::*;

impl ModuleFrame {
    pub(super) fn paint_card(&self, painter: &mut Painter) -> Result<(), DrawError> {
        let size = painter.size();
        let surface = painter.color(ColorRole::Surface);
        let chrome = painter.color(ColorRole::SurfaceContainer);
        let border = painter.color(ColorRole::Outline);
        let radius = painter.metric(MetricRole::CornerRadius);
        let border_width = painter.metric(MetricRole::BorderWidth);
        let title_height = title_height(painter.metric(MetricRole::ControlHeight));
        let frame_rect = Rect::from_size(size);
        let frame_shape = Shape::rounded(Length::new(radius)?);
        let inner_radius = Length::new((radius - border_width).max(0.0))?;
        painter.draw_shape(
            frame_rect,
            frame_shape,
            ShapeStyle::fill(surface).with_border(Length::new(border_width)?, border),
        )?;
        let dark = is_dark(surface, painter.color(ColorRole::OnSurface));
        let accent = self.category.map(|category| accent(category, dark));
        let title = match accent {
            Some(accent) => chrome.mix(accent, TITLE_TINT)?,
            None => chrome,
        };
        let top_shape = Shape::RECTANGLE
            .with_corner(CornerPosition::TopLeft, Corner::round(inner_radius))
            .with_corner(CornerPosition::TopRight, Corner::round(inner_radius));
        painter.fill_shape(
            Rect::new(
                border_width,
                border_width,
                (size.width() - 2.0 * border_width).max(0.0),
                (title_height - border_width).max(0.0),
            )?,
            top_shape,
            title,
        )?;
        if let Some(accent) = accent {
            let accent_shape =
                Shape::RECTANGLE.with_corner(CornerPosition::TopLeft, Corner::round(inner_radius));
            painter.fill_shape(
                Rect::new(
                    border_width,
                    border_width,
                    ACCENT_WIDTH,
                    (title_height - border_width).max(0.0),
                )?,
                accent_shape,
                accent,
            )?;
        }
        let bottom_shape = Shape::RECTANGLE
            .with_corner(CornerPosition::BottomLeft, Corner::round(inner_radius))
            .with_corner(CornerPosition::BottomRight, Corner::round(inner_radius));
        painter.fill_shape(
            Rect::new(
                border_width,
                size.height() - FOOTER_HEIGHT,
                (size.width() - 2.0 * border_width).max(0.0),
                (FOOTER_HEIGHT - border_width).max(0.0),
            )?,
            bottom_shape,
            chrome,
        )?;
        for y in [title_height, size.height() - FOOTER_HEIGHT] {
            painter.fill_line(
                Rect::new(
                    border_width,
                    y,
                    (size.width() - 2.0 * border_width).max(0.0),
                    border_width,
                )?,
                border,
            );
        }
        let (left, right) = self.rails.get();
        for x in [left, size.width() - right - border_width] {
            if x > 0.0 && x < size.width() - border_width {
                painter.fill_line(
                    Rect::new(
                        x,
                        title_height + border_width,
                        border_width,
                        (size.height() - title_height - FOOTER_HEIGHT - border_width).max(0.0),
                    )?,
                    border,
                );
            }
        }
        for port in &self.ports {
            let center = ports::socket(size, &self.ports, *port, title_height)?;
            let r = SOCKET_RADIUS;
            let color = painter.color(port.signal.role());
            if self.connected.contains(port) {
                let edge = match port.direction {
                    PortDirection::Input => 0.0,
                    PortDirection::Output => size.width(),
                };
                let thickness = port.signal.weight();
                painter.fill_rect(
                    Rect::new(
                        edge.min(center.x()),
                        center.y() - thickness / 2.0,
                        (edge - center.x()).abs(),
                        thickness,
                    )?,
                    color,
                );
            }
            // A connected socket is filled, a free one is a ring.
            let fill = if self.connected.contains(port) {
                color
            } else {
                surface
            };
            painter.draw_shape(
                Rect::new(center.x() - r, center.y() - r, 2.0 * r, 2.0 * r)?,
                Shape::rounded(Length::new(r)?),
                ShapeStyle::fill(fill).with_border(Length::new(1.75)?, color),
            )?;
            // A matrix route reads the output: a square at its center, in
            // the colour the fill leaves free.
            let key = self.keys.iter().find(|(_, p)| p == port).map(|(k, _)| k);
            if key.is_some_and(|key| self.routed_now.contains(key)) {
                let mark = if fill == color { surface } else { color };
                painter.fill_rect(
                    Rect::new(center.x() - 2.5, center.y() - 2.5, 5.0, 5.0)?,
                    mark,
                );
            }
        }
        painter.clip_children_shape(
            LayerClip::new(frame_rect, frame_shape).with_inset(Length::new(border_width)?),
        );
        Ok(())
    }
}
