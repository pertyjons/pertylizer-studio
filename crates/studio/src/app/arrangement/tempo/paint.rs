//! Paints the row, and says what it shows.
use super::*;
use crate::components::{inspection::object, interval::Geometry};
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

    fn y(self, tempo: TempoBpm) -> f32 {
        let part = (tempo.as_f64() - self.low) / (self.high - self.low);
        let (above, below) = LINE;
        TOP + ROW - below - part as f32 * (ROW - above - below)
    }
}

impl Timeline {
    /// The points as they are, or as a drag would make them, and which one is chosen.
    fn shown_tempo(&self) -> (&[TempoChange], Option<usize>) {
        match &self.tempo.drag {
            Some(drag) => (&drag.points, Some(drag.index)),
            None => {
                let points = &self.tempo.points;
                let chosen = (self.tempo.chosen)
                    .and_then(|at| points.iter().position(|point| point.at == at));
                (points, chosen)
            }
        }
    }

    pub(in crate::app::arrangement) fn paint_tempo(
        &self,
        p: &mut Painter,
        g: Geometry,
    ) -> Result<(), DrawError> {
        if g.body.y() <= TOP {
            return Ok(());
        }
        let ink = p.color(ColorRole::OnSurface);
        let (points, chosen) = self.shown_tempo();
        let muted = p.color(ColorRole::Muted);
        let style = TextStyle::Caption;
        (p.text("Tempo", None, style)?).paint(p, Point::new(8., TOP + 3.)?, muted)?;
        if let Some(at) = self.playhead
            && let Ok((tempo, _)) = heard(points, SongTick::new(at.as_u64()))
        {
            let text = format!("{} BPM", super::label(tempo));
            (p.text(&text, None, style)?).paint(p, Point::new(8., TOP + 22.)?, ink)?;
        }
        let (left, right) = (g.body.x(), g.body.x() + g.body.width());
        let row = Rect::new(left, TOP, right - left, ROW)?;
        let scale = Scale::of(points);
        let color = p.color(ColorRole::Primary);
        p.with_clip(row, |p| -> Result<(), DrawError> {
            p.fill_rect(
                Rect::new(left, TOP + 1., right - left, ROW - 2.)?,
                p.color(ColorRole::SurfaceContainer),
            );
            let stroke = StrokeStyle::new(Length::from(2));
            p.stroke_polyline(&line(g, scale, points)?, stroke, color)?;
            for (index, point) in points.iter().enumerate() {
                let x = g.x(bars(point.at.as_u64()));
                let end = (points.get(index + 1)).map_or(right, |next| g.x(bars(next.at.as_u64())));
                if end < left || x > right {
                    continue;
                }
                let y = scale.y(point.bpm);
                let here = chosen == Some(index);
                let size = if here { 10. } else { 8. };
                let dot = Rect::new(x - size / 2., y - size / 2., size, size)?;
                p.fill_ellipse(dot, if here { ink } else { color })?;
                // The number of a point that is out of view stays at the edge.
                let from = (x + 4.).max(left + 4.);
                if end - from > 20. {
                    let text = super::label(point.bpm);
                    let ink = if here { ink } else { muted };
                    p.fitted_text(&text, end - from, style, TextOverflow::Ellipsis)?
                        .layout()
                        .paint(p, Point::new(from, TOP + 2.)?, ink)?;
                }
            }
            Ok(())
        })
    }

    pub(in crate::app::arrangement) fn inspect_tempo(&self, g: Geometry) -> Value {
        let (points, chosen) = self.shown_tempo();
        let scale = Scale::of(points);
        let shown = points.iter().enumerate().map(|(index, point)| {
            object([
                ("bar", Value::Number(bars(point.at.as_u64()) + 1.)),
                ("bpm", Value::Number(point.bpm.as_f64())),
                ("ramp", Value::Bool(point.shape == TempoShape::LinearPeriod)),
                ("selected", Value::Bool(chosen == Some(index))),
                ("x", Value::from(g.x(bars(point.at.as_u64())))),
                ("y", Value::from(scale.y(point.bpm))),
            ])
        });
        object([
            ("visible", Value::Bool(g.body.y() > TOP)),
            ("points", Value::List(shown.collect())),
        ])
    }
}

/// From each point to the next, and from the last one to the edge.
fn line(g: Geometry, scale: Scale, points: &[TempoChange]) -> Result<Vec<Point>, DrawError> {
    let mut line = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let (x, y) = (g.x(bars(point.at.as_u64())), scale.y(point.bpm));
        line.push(Point::new(x, y)?);
        let Some(next) = points.get(index + 1) else {
            line.push(Point::new(x.max(g.body.x() + g.body.width()), y)?);
            break;
        };
        let end = g.x(bars(next.at.as_u64()));
        if point.shape == TempoShape::Step {
            line.push(Point::new(end, y)?);
            continue;
        }
        for part in 1..PARTS {
            let part = f32::from(part) / f32::from(PARTS);
            let tempo = point.bpm.on_ramp(next.bpm, f64::from(part));
            let y = scale.y(tempo.unwrap_or(point.bpm));
            line.push(Point::new(x + (end - x) * part, y)?);
        }
    }
    Ok(line)
}
