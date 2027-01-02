//! The plot an envelope editor draws on: a framed area, a curve with its fill
//! and the handles a pointer drags.
use pert_ui::GeometryError;
use pert_ui::component::*;
use pert_ui::{FillRule, PathBuilder};
use perty_core::units::Seconds;

/// Space between the frame and the plotted area.
pub(super) const INSET: f32 = 10.0;
/// How near a press must land to take a handle.
pub(super) const REACH: f32 = 12.0;

/// The plotted area inside a frame of `size`.
pub(super) fn area(size: Size) -> Result<Rect, GeometryError> {
    Rect::new(
        INSET,
        INSET + 6.0,
        (size.width() - 2.0 * INSET).max(1.0),
        (size.height() - 2.0 * INSET - 6.0).max(1.0),
    )
}

/// The frame and a light grid of quarters.
pub(super) fn frame(painter: &mut Painter, size: Size) -> Result<(), DrawError> {
    let surface = painter.color(ColorRole::SurfaceContainer);
    let outline = painter.color(ColorRole::Outline);
    painter.draw_shape(
        Rect::from_size(size),
        Shape::rounded(Length::new(painter.metric(MetricRole::CornerRadius))?),
        ShapeStyle::fill(surface).with_border(
            Length::new(painter.metric(MetricRole::BorderWidth))?,
            outline,
        ),
    )?;
    let plot = area(size)?;
    let grid = outline.with_alpha(0.35)?;
    for step in 1..4 {
        let x = plot.x() + plot.width() * step as f32 / 4.0;
        let y = plot.y() + plot.height() * step as f32 / 4.0;
        painter.fill_line(Rect::new(x, plot.y(), 1.0, plot.height())?, grid);
        painter.fill_line(Rect::new(plot.x(), y, plot.width(), 1.0)?, grid);
    }
    Ok(())
}

/// A polyline from the baseline and back, filled lightly beneath its stroke.
pub(crate) fn curve(
    painter: &mut Painter,
    points: &[Point],
    baseline: f32,
    color: Color,
) -> Result<(), DrawError> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Ok(());
    };
    let mut fill = PathBuilder::new().move_to(Point::new(first.x(), baseline)?);
    for point in points {
        fill = fill.line_to(*point);
    }
    let fill = fill
        .line_to(Point::new(last.x(), baseline)?)
        .close()
        .build()
        .map_err(DrawError::from)?;
    painter.fill_path(&fill, FillRule::NonZero, color.with_alpha(0.15)?)?;
    painter.stroke_polyline(points, StrokeStyle::new(Length::new(2.0)?), color)
}

/// A handle: larger while hovered, outlined while dragged.
pub(crate) fn handle(
    painter: &mut Painter,
    center: Point,
    color: Color,
    hovered: bool,
    dragged: bool,
) -> Result<(), DrawError> {
    let radius = if dragged {
        6.0
    } else if hovered {
        5.0
    } else {
        4.0
    };
    let rect = Rect::new(
        center.x() - radius,
        center.y() - radius,
        2.0 * radius,
        2.0 * radius,
    )?;
    let style = if dragged {
        ShapeStyle::fill(painter.color(ColorRole::Surface)).with_border(Length::new(2.0)?, color)
    } else {
        ShapeStyle::fill(color)
    };
    painter.draw_shape(rect, Shape::rounded(Length::new(radius)?), style)
}

/// A caption drawn at `at`, kept inside the frame.
pub(super) fn caption(
    painter: &mut Painter,
    text: &str,
    at: Point,
    role: ColorRole,
) -> Result<(), DrawError> {
    let layout = painter.text(text, None, pert_ui::TextStyle::Caption)?;
    let size = painter.size();
    let x = at
        .x()
        .min(size.width() - layout.size().width() - 4.0)
        .max(4.0);
    let y = at
        .y()
        .min(size.height() - layout.size().height() - 2.0)
        .max(2.0);
    layout.paint(painter, Point::new(x, y)?, painter.color(role))
}

/// Seconds as a reader expects them: milliseconds below one second.
pub(super) fn seconds(value: Seconds) -> String {
    let value = value.as_f32();
    if value < 1.0 {
        format!("{:.0} ms", value * 1000.0)
    } else {
        format!("{value:.2} s")
    }
}

/// The nearest of `points` within reach of `at`.
pub(crate) fn nearest(points: &[Point], at: Point) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| (index, point.distance(at)))
        .filter(|(_, distance)| *distance <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

/// Bends use the same signed range in ADSR and MSEG.
pub(super) fn bend(
    axis: &mut crate::components::drag::DragAxis,
    y: f32,
    height: f32,
    rising: bool,
    fine: bool,
) -> f32 {
    let direction = if rising { 2. } else { -2. };
    axis.advance(y, direction / f64::from(height), fine, (-1., 1.)) as f32
}
