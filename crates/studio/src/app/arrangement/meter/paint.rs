//! Paints the row, and says what it shows.
use super::*;
use crate::{
    app::arrangement::changes::in_view,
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
        let (color, ink) = (p.color(ColorRole::Primary), p.color(ColorRole::OnSurface));
        let (left, right) = (g.body.x(), g.body.x() + g.body.width());
        self.paint_row::<MeterChange>(p, g, |p| {
            for shown in in_view(g, points, chosen) {
                let line = Rect::new(shown.x, top + 1., 2., height - 2.)?;
                p.fill_rect(line, if shown.chosen { ink } else { color });
                // The meter of bars that begin out of view stays at the edge.
                let from = (shown.x + 6.).max(left + 6.);
                let text = p.text(&label(shown.point.meter), None, TextStyle::Caption)?;
                let size = text.size();
                if from + size.width() > shown.end.min(right) {
                    continue;
                }
                if shown.chosen {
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
                ("x", Value::from(bars::x(g, point.at))),
            ])
        });
        object([
            ("visible", Value::Bool(self.meter.shown)),
            ("y", Value::from(MeterChange::top(self))),
            ("points", Value::List(shown.collect())),
        ])
    }
}
