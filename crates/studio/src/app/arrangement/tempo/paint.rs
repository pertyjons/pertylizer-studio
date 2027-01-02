//! Paints the row, and says what it shows.
use super::*;
use crate::components::{inspection::object, interval::Geometry};
use changes::x;
use pert_ui::{InspectValue as Value, StrokeStyle, TextOverflow, TextStyle};

/// The line lies below the numbers.
const LINE: (f32, f32) = (22., 8.);
/// The parts that a ramp is drawn with. Its line bends a little.
const PARTS: u8 = 12;
/// The least difference between the top and the bottom of the line.
const SPAN: f64 = 20.;

/// Where a tempo lies in the row.
#[derive(Clone, Copy)]
struct Scale {
    low: f64,
    high: f64,
}

impl Scale {
    fn of(points: &[TempoChange]) -> Self {
        let tempos = points.iter().map(|point| point.bpm.as_f64());
        let low = tempos.clone().fold(f64::INFINITY, f64::min);
        let high = tempos.fold(0., f64::max);
        let more = ((SPAN - (high - low)) / 2.).max(0.);
        Self {
            low: low - more,
            high: high + more,
        }
    }

    /// So far below the top of the row.
    fn y(self, tempo: TempoBpm) -> f32 {
        let part = (tempo.as_f64() - self.low) / (self.high - self.low);
        let (above, below) = LINE;
        let row = TempoChange::ROW;
        row - below - part as f32 * (row - above - below)
    }
}

impl Timeline {
    pub(in crate::app::arrangement) fn paint_tempo(
        &self,
        p: &mut Painter,
        g: Geometry,
    ) -> Result<(), DrawError> {
        if !self.tempo.shown {
            return Ok(());
        }
        let top = TempoChange::top(self);
        let ink = p.color(ColorRole::OnSurface);
        let (points, chosen) = self.tempo.drawn();
        let muted = p.color(ColorRole::Muted);
        let style = TextStyle::Caption;
        (p.text("Tempo", None, style)?).paint(p, Point::new(8., top + 3.)?, muted)?;
        if let Some(at) = self.playhead
            && let Ok(tempo) = TempoChange::heard(points, SongTick::new(at.as_u64()))
        {
            (p.text(&tempo.label(), None, style)?).paint(p, Point::new(8., top + 22.)?, ink)?;
        }
        let (left, right) = (g.body.x(), g.body.x() + g.body.width());
        let row = Rect::new(left, top, right - left, TempoChange::ROW)?;
        let scale = Scale::of(points);
        let color = p.color(ColorRole::Primary);
        p.with_clip(row, |p| -> Result<(), DrawError> {
            p.fill_rect(
                Rect::new(left, top + 1., right - left, TempoChange::ROW - 2.)?,
                p.color(ColorRole::SurfaceContainer),
            );
            let stroke = StrokeStyle::new(Length::from(2));
            p.stroke_polyline(&line(g, top, scale, points)?, stroke, color)?;
            for (index, point) in points.iter().enumerate() {
                let end = (points.get(index + 1)).map_or(right, |next| x(g, next));
                let x = x(g, point);
                if end < left || x > right {
                    continue;
                }
                let y = top + scale.y(point.bpm);
                let here = chosen == Some(index);
                let size = if here { 10. } else { 8. };
                let dot = Rect::new(x - size / 2., y - size / 2., size, size)?;
                p.fill_ellipse(dot, if here { ink } else { color })?;
                // The number of a point that is out of view stays at the edge.
                let from = (x + 4.).max(left + 4.);
                if end - from > 20. {
                    let text = label(point.bpm);
                    let ink = if here { ink } else { muted };
                    p.fitted_text(&text, end - from, style, TextOverflow::Ellipsis)?
                        .layout()
                        .paint(p, Point::new(from, top + 2.)?, ink)?;
                }
            }
            Ok(())
        })
    }

    pub(in crate::app::arrangement) fn inspect_tempo(&self, g: Geometry) -> Value {
        let (points, chosen) = self.tempo.drawn();
        let (top, scale) = (TempoChange::top(self), Scale::of(points));
        let shown = points.iter().enumerate().map(|(index, point)| {
            object([
                ("bar", Value::Number(self.bars.position(point.at) + 1.)),
                ("bpm", Value::Number(point.bpm.as_f64())),
                ("ramp", Value::Bool(point.shape == TempoShape::LinearPeriod)),
                ("selected", Value::Bool(chosen == Some(index))),
                ("x", Value::from(x(g, point))),
                ("y", Value::from(top + scale.y(point.bpm))),
            ])
        });
        object([
            ("visible", Value::Bool(self.tempo.shown)),
            ("points", Value::List(shown.collect())),
        ])
    }
}

/// From each point to the next, and from the last one to the edge.
fn line(
    g: Geometry,
    top: f32,
    scale: Scale,
    points: &[TempoChange],
) -> Result<Vec<Point>, DrawError> {
    let mut line = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let (start, y) = (x(g, point), top + scale.y(point.bpm));
        line.push(Point::new(start, y)?);
        let Some(next) = points.get(index + 1) else {
            line.push(Point::new(start.max(g.body.x() + g.body.width()), y)?);
            break;
        };
        let end = x(g, next);
        if point.shape == TempoShape::Step {
            line.push(Point::new(end, y)?);
            continue;
        }
        for part in 1..PARTS {
            let part = f32::from(part) / f32::from(PARTS);
            let tempo = point.bpm.on_ramp(next.bpm, f64::from(part));
            let y = top + scale.y(tempo.unwrap_or(point.bpm));
            line.push(Point::new(start + (end - start) * part, y)?);
        }
    }
    Ok(line)
}
