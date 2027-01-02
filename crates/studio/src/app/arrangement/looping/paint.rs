//! Paints the strip, and says what it shows.
use super::*;
use crate::components::{inspection::object, interval::Geometry};
use pert_ui::{InspectValue as Value, TextStyle};

impl Timeline {
    pub(in crate::app::arrangement) fn paint_loop(
        &self,
        p: &mut Painter,
        g: Geometry,
    ) -> Result<(), DrawError> {
        let muted = p.color(ColorRole::Muted);
        let name = p.text("Loop", None, TextStyle::Micro)?;
        name.paint(p, Point::new(8., START)?, muted)?;
        let strip = Rect::new(g.body.x(), START, g.body.width(), STRIP)?;
        p.with_clip(strip, |p| -> Result<(), DrawError> {
            let drawn = self.loop_drag.as_ref().and_then(|drag| drag.span);
            let own = self.around.map(|own| ((own.start, own.end), own.enabled));
            let Some(((start, end), on)) = drawn.map(|span| (span, true)).or(own) else {
                let text = p.text("Drag over bars to loop them", None, TextStyle::Micro)?;
                return text.paint(p, Point::new(strip.x() + 6., START)?, muted);
            };
            let (left, right) = (bars::x(g, start), bars::x(g, end));
            let (color, strength) = if on {
                (p.color(ColorRole::Primary), 0.45)
            } else {
                (muted, 0.15)
            };
            p.draw_shape(
                Rect::new(left, START + 1., (right - left).max(2.), STRIP - 2.)?,
                Shape::RECTANGLE,
                ShapeStyle::fill(color.scale_alpha(strength)?).with_border(Length::from(1), color),
            )
        })?;
        if let Some(own) = self.around.filter(|own| own.enabled) {
            // Where playback turns, over the bar numbers.
            let top = crate::components::interval::MAP_HEIGHT;
            let edges = [own.start, own.end].map(|at| bars::x(g, at));
            for x in edges {
                if (strip.x()..strip.x() + strip.width()).contains(&x) {
                    let line = Rect::new(x, top, 1., START - top)?;
                    p.fill_line(line, p.color(ColorRole::Primary));
                }
            }
        }
        Ok(())
    }

    pub(in crate::app::arrangement) fn inspect_loop(&self, g: Geometry) -> Value {
        let Some(own) = self.around else {
            return Value::Bool(false);
        };
        let [start, end] = [own.start, own.end].map(|at| self.bars.position(at));
        let [left, right] = [own.start, own.end].map(|at| bars::x(g, at));
        object([
            ("on", Value::Bool(own.enabled)),
            ("start_bar", Value::Number(start + 1.)),
            ("bars", Value::Number(end - start)),
            ("y", Value::from(START)),
            ("height", Value::from(STRIP)),
            ("x", Value::from(left)),
            ("width", Value::from(right - left)),
        ])
    }
}
