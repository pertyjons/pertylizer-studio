//! Paints the row, and says what it shows.
use super::*;
use crate::{
    app::arrangement::changes::x,
    components::{inspection::object, interval::Geometry},
};
use pert_ui::{InspectValue as Value, TextStyle};

impl Timeline {
    pub(in crate::app::arrangement) fn paint_meter(
        &self,
        p: &mut Painter,
        g: Geometry,
    ) -> Result<(), DrawError> {
        if !self.meter.shown {
            return Ok(());
        }
        let (top, height) = (MeterChange::top(self), MeterChange::ROW);
        let (points, chosen) = self.meter.drawn();
        let (muted, ink) = (p.color(ColorRole::Muted), p.color(ColorRole::OnSurface));
        let style = TextStyle::Caption;
        (p.text("Meter", None, style)?).paint(p, Point::new(8., top + 3.)?, muted)?;
        let (left, right) = (g.body.x(), g.body.x() + g.body.width());
        let row = Rect::new(left, top, right - left, height)?;
        let color = p.color(ColorRole::Primary);
        p.with_clip(row, |p| -> Result<(), DrawError> {
            p.fill_rect(
                Rect::new(left, top + 1., right - left, height - 2.)?,
                p.color(ColorRole::SurfaceContainer),
            );
            for (index, point) in points.iter().enumerate() {
                let end = (points.get(index + 1)).map_or(right, |next| x(g, next));
                let x = x(g, point);
                if end < left || x > right {
                    continue;
                }
                let here = chosen == Some(index);
                let line = Rect::new(x, top + 1., 2., height - 2.)?;
                p.fill_rect(line, if here { ink } else { color });
                // The meter of bars that begin out of view stays at the edge.
                let from = (x + 6.).max(left + 6.);
                let text = p.text(&label(point.meter), None, style)?;
                let size = text.size();
                if from + size.width() > end.min(right) {
                    continue;
                }
                if here {
                    let mark = Rect::new(from - 2., top + 2., size.width() + 4., height - 4.)?;
                    p.fill_rect(mark, p.color(ColorRole::Selection));
                }
                text.paint(p, Point::new(from, top + 3.)?, ink)?;
            }
            Ok(())
        })
    }

    pub(in crate::app::arrangement) fn inspect_meter(&self, g: Geometry) -> Value {
        let (points, chosen) = self.meter.drawn();
        let shown = points.iter().enumerate().map(|(index, point)| {
            object([
                ("bar", Value::Number(self.bars.position(point.at) + 1.)),
                ("meter", Value::Text(label(point.meter))),
                ("selected", Value::Bool(chosen == Some(index))),
                ("x", Value::from(x(g, point))),
            ])
        });
        object([
            ("visible", Value::Bool(self.meter.shown)),
            ("y", Value::from(MeterChange::top(self))),
            ("points", Value::List(shown.collect())),
        ])
    }
}
