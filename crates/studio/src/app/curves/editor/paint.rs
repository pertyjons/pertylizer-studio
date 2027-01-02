//! Paints the scale, the curve and its handles.
use super::*;
use crate::components::interval::{MAP_HEIGHT, Span};
use pert_ui::TextStyle;

impl Editor {
    pub(super) fn paint_curve(&self, p: &mut Painter) -> Result<(), DrawError> {
        let ink = p.color(ColorRole::OnSurface);
        let (Ok(plot), Some(g)) = (&self.plot, self.grid.get()) else {
            let text = (self.plot.as_ref().err()).map_or("Enlarge the panel", String::as_str);
            return p.text(text, None, TextStyle::Caption)?.paint(
                p,
                Point::new(8., 4.)?,
                p.color(ColorRole::Muted),
            );
        };
        let accent = p.color(ColorRole::Primary);
        let clip = self.color.unwrap_or(accent);
        let cells = self.cells(g);
        g.ruler(p, &cells)?;
        let spans = self.clips.iter().map(|&(start, end)| Span {
            row: 0,
            start,
            end,
            color: clip,
            selected: false,
        });
        let playhead = self.playhead.map(|at| self.sheet.column(at));
        g.overview(p, spans, playhead)?;
        self.paint_scale(p, g, plot.scale)?;
        p.with_clip(g.body, |p| -> Result<(), DrawError> {
            self.paint_sheet(p, g, &cells, clip)?;
            self.paint_line(p, g, accent)?;
            self.paint_band(p, accent)
        })?;
        if let Some(x) = playhead.map(|at| g.x(at))
            && (self.sheet.left..p.size().width()).contains(&x)
        {
            let height = p.size().height() - MAP_HEIGHT;
            p.fill_line(Rect::new(x, MAP_HEIGHT, 2., height)?, ink);
        }
        Ok(())
    }

    /// The lane's highest, middle and lowest value, beside the curve.
    fn paint_scale(&self, p: &mut Painter, g: Geometry, scale: Scale) -> Result<(), DrawError> {
        let marks: &[f32] = if scale.stepped() {
            &[1., 0.]
        } else {
            &[1., 0.5, 0.]
        };
        let gutter = Rect::new(0., g.body.y(), self.sheet.left, g.body.height())?;
        let muted = p.color(ColorRole::Muted);
        p.with_clip(gutter, |p| -> Result<(), DrawError> {
            for value in marks {
                let text = p.text(&scale.text(*value), None, TextStyle::Caption)?;
                let size = text.size();
                let lowest = g.body.y() + g.body.height() - size.height();
                let y = (Self::y(g, *value) - size.height() / 2.).clamp(g.body.y(), lowest);
                let x = (self.sheet.left - size.width() - 6.).max(2.);
                text.paint(p, Point::new(x, y)?, muted)?;
            }
            Ok(())
        })
    }

    fn paint_sheet(
        &self,
        p: &mut Painter,
        g: Geometry,
        cells: &[RulerCell],
        clip: Color,
    ) -> Result<(), DrawError> {
        let (top, height) = (g.body.y(), g.body.height());
        for cell in cells {
            let (x, end) = (g.x(cell.start), g.x(cell.end));
            p.fill_rect(
                Rect::new(x + 1., top, (end - x - 2.).max(0.), height)?,
                p.color(ColorRole::SurfaceContainer),
            );
        }
        let (left, right) = (g.body.x(), g.body.x() + g.body.width());
        for &(start, end) in &self.clips {
            let (start, end) = (g.x(start).max(left), g.x(end).min(right));
            if end > start {
                p.fill_rect(
                    Rect::new(start, top, end - start, height)?,
                    clip.with_alpha(0.1)?,
                );
            }
        }
        let line = p.color(ColorRole::Outline).with_alpha(0.35)?;
        for value in [0., 0.25, 0.5, 0.75, 1.] {
            let y = Self::y(g, value);
            p.fill_line(Rect::new(left, y, g.body.width(), 1.)?, line);
        }
        Ok(())
    }

    fn paint_line(&self, p: &mut Painter, g: Geometry, accent: Color) -> Result<(), DrawError> {
        let points = self.points();
        let unit = self.sheet.unit.as_u64() as f64;
        let (first, count) = g.window();
        let trace = match &self.plot {
            Ok(plot) if plot.scale.stepped() => shape::switches,
            _ => shape::trace,
        };
        let line = trace(points, first * unit, (first + count) * unit)
            .into_iter()
            .map(|(at, value)| Point::new(g.x(at / unit), Self::y(g, value)))
            .collect::<Result<Vec<_>, _>>()?;
        if line.len() > 1 {
            curve_plot::curve(p, &line, Self::y(g, 0.), accent)?;
        }
        let held = self.drag.as_ref().map(|drag| drag.handle);
        let ringed = match &self.drag {
            // A single point under the pointer shows that it is held.
            Some(drag) if drag.group.len() == 1 => None,
            Some(drag) => Some(&drag.group),
            None => Some(&self.selected),
        };
        let active = held.or(self.hovered);
        let visible = |place: Point| {
            place.x() > g.body.x() - 8. && place.x() < g.body.x() + g.body.width() + 8.
        };
        let outline = StrokeStyle::new(Length::new(1.5)?);
        for (index, point) in points.iter().enumerate() {
            if let Some(place) = self.bend(g, index)?.filter(|place| visible(*place)) {
                let radius = if active == Some(Handle::Bend(index)) {
                    5.
                } else {
                    3.5
                };
                p.stroke_path(
                    &pert_ui::Path::circle(place, Length::new(radius)?).map_err(DrawError::from)?,
                    outline,
                    accent.with_alpha(0.8)?,
                )?;
            }
            let place = self.place(g, point)?;
            if !visible(place) {
                continue;
            }
            let handle = Some(Handle::Knot(index));
            if ringed.is_some_and(|group| group.contains(&index)) {
                p.stroke_path(
                    &pert_ui::Path::circle(place, Length::new(7.)?).map_err(DrawError::from)?,
                    outline,
                    p.color(ColorRole::OnSurface),
                )?;
            }
            curve_plot::handle(p, place, accent, active == handle, held == handle)?;
        }
        Ok(())
    }

    /// The rectangle that selects points.
    fn paint_band(&self, p: &mut Painter, accent: Color) -> Result<(), DrawError> {
        let Some((from, to, _)) = self.band else {
            return Ok(());
        };
        p.draw_shape(
            Rect::from_corners(from, to)?,
            Shape::RECTANGLE,
            ShapeStyle::fill(accent.scale_alpha(0.14)?).with_border(Length::from(1), accent),
        )
    }
}
