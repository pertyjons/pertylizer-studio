//! Paints the strip, and says what it shows.
use super::*;
use crate::components::{
    inspection::{identity, object},
    interval::{Geometry, HEADER},
};
use pert_ui::{InspectValue as Value, TextOverflow, TextStyle};

impl Timeline {
    pub(in crate::app::arrangement) fn paint_sections(
        &self,
        p: &mut Painter,
        g: Geometry,
    ) -> Result<(), DrawError> {
        let ink = p.color(ColorRole::OnSurface);
        let muted = p.color(ColorRole::Muted);
        p.text("Sections", None, TextStyle::Caption)?.paint(
            p,
            Point::new(8., HEADER + 3.)?,
            muted,
        )?;
        let strip = Rect::new(g.body.x(), HEADER, g.body.width(), STRIP)?;
        p.with_clip(strip, |p| -> Result<(), DrawError> {
            if self.parts.is_empty() && self.part_drag.is_none() {
                let text = "Drag over bars to name a part of the song";
                let place = Point::new(strip.x() + 6., HEADER + 3.)?;
                p.text(text, None, TextStyle::Caption)?
                    .paint(p, place, muted)?;
            }
            for section in &self.parts {
                let Some((left, width)) = visible(g, section) else {
                    continue;
                };
                let rect = Rect::new(left + 1., HEADER + 1., (width - 1.).max(1.), STRIP - 2.)?;
                let [r, green, b, _] = section.color.as_rgba();
                let color = Color::from_srgb8(r, green, b, 255);
                let chosen = self.part == Some(section.id);
                let strength = if chosen { 0.65 } else { 0.35 };
                p.fill_rect(rect, color.scale_alpha(strength)?);
                p.fill_rect(Rect::new(rect.x(), rect.y(), 3., rect.height())?, color);
                if chosen {
                    let width = Length::new(p.metric(pert_ui::MetricRole::FocusWidth))?;
                    p.stroke_shape(rect, pert_ui::Shape::RECTANGLE, width, ink)?;
                }
                if rect.width() > 16. {
                    let room = rect.width() - 10.;
                    let style = TextStyle::Caption;
                    p.fitted_text(title(section), room, style, TextOverflow::Ellipsis)?
                        .layout()
                        .paint(p, Point::new(rect.x() + 7., HEADER + 3.)?, ink)?;
                }
            }
            if let Some(Drag {
                span: Ok((start, end)),
                ..
            }) = &self.part_drag
            {
                let (left, right) = (g.x(bars(start.as_u64())), g.x(bars(end.as_u64())));
                let color = p.color(ColorRole::Primary);
                p.draw_shape(
                    Rect::new(left, HEADER, right - left, STRIP)?,
                    Shape::RECTANGLE,
                    ShapeStyle::fill(color.scale_alpha(0.25)?).with_border(Length::from(2), color),
                )?;
            }
            Ok(())
        })
    }

    /// `x` and `width` describe the part that is in view.
    pub(in crate::app::arrangement) fn inspect_sections(&self, g: Geometry) -> Value {
        let sections = self.parts.iter().filter_map(|section| {
            let (left, width) = visible(g, section)?;
            let (start, end) = (section.start.as_u64(), section.end().as_u64());
            Some(object([
                ("section", identity(section.id.as_u64())),
                ("name", Value::Text(title(section).to_owned())),
                ("start_bar", Value::Number(bars(start) + 1.)),
                ("bars", Value::Number(bars(end - start))),
                ("selected", Value::Bool(self.part == Some(section.id))),
                ("x", Value::from(left)),
                ("width", Value::from(width)),
            ]))
        });
        object([
            ("y", Value::from(HEADER)),
            ("height", Value::from(STRIP)),
            ("shown", Value::List(sections.collect())),
        ])
    }
}

/// Where the visible part of a section starts, and how wide it is.
fn visible(g: Geometry, section: &Section) -> Option<(f32, f32)> {
    let edge = g.body.x() + g.body.width();
    let left = g.x(bars(section.start.as_u64())).max(g.body.x());
    let right = g.x(bars(section.end().as_u64())).min(edge);
    (right > left).then_some((left, right - left))
}
