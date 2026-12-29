//! Paints the dial.
use super::*;

impl ProgressiveKnob {
    pub(super) fn paint_dial(&self, p: &mut Painter) -> Result<(), DrawError> {
        let control = Self::dial(p.size())?;
        let active_contrast = self.editable || self.read_only;
        let role = |role| {
            if active_contrast {
                role
            } else {
                ColorRole::Muted
            }
        };
        let [x, y, side, _] = control.values();
        // Face units as in pert-ui's knob lab: 52 units reach the dial's edge.
        let unit = (side * 0.5 - p.metric(MetricRole::FocusWidth)) / 52.0;
        if unit > 0.0 {
            let center = Point::new(x + side * 0.5, y + side * 0.5)?;
            let exact = self.scale.position(self.value);
            let below = f64::from(self.value) < self.scale.low;
            let above = exact > 1.0;
            let n = exact.clamp(0.0, 1.0);
            let warm = self.scale.warm();
            let at = |position: f32, r: f32| {
                let angle = (START_DEGREES + SWEEP_DEGREES * position).to_radians();
                Point::new(
                    center.x() + r * unit * angle.cos(),
                    center.y() + r * unit * angle.sin(),
                )
            };
            let dot = |p: &mut Painter, point: Point, r: f32, role: ColorRole| {
                let r = r * unit;
                let color = p.color(role);
                p.fill_ellipse(
                    Rect::new(point.x() - r, point.y() - r, 2.0 * r, 2.0 * r)?,
                    color,
                )
            };
            let line = |p: &mut Painter, from: Point, to: Point, width: f32, role: ColorRole| {
                let color = p.color(role);
                p.stroke_polyline(
                    &[from, to],
                    StrokeStyle::new(Length::new((width * unit).max(0.8))?)
                        .with_cap(LineCap::Round),
                    color,
                )
            };
            let tint = |t: f32| {
                role(if t >= warm {
                    ColorRole::Warning
                } else {
                    ColorRole::Primary
                })
            };
            let face = if self.editable && self.hovered {
                ColorRole::SurfaceHover
            } else {
                ColorRole::SurfaceContainer
            };
            // The track widens along the turn; the lit part runs to the value.
            for i in 0..SEGMENTS {
                let from = f32::from(i) / f32::from(SEGMENTS);
                let to = f32::from(i + 1) / f32::from(SEGMENTS);
                let width = 1.5 + 9.0 * to;
                let lit = !below && to <= n + 0.5 / f32::from(SEGMENTS);
                let (width, role) = if lit {
                    (width, tint(from))
                } else {
                    (width * 0.45, ColorRole::Outline)
                };
                line(p, at(from, 43.0)?, at(to, 43.0)?, width, role)?;
            }
            dot(p, center, 35.0, ColorRole::Muted)?;
            dot(p, center, 30.0, face)?;
            let pointer = if below {
                role(ColorRole::Warning)
            } else {
                tint(n)
            };
            line(p, at(n, 6.0)?, at(n, 28.0)?, 7.0, pointer)?;
            // A value off the scale: a dot beyond the end it rests against.
            if below || above {
                let beyond = if above { 1.05 } else { -0.05 };
                dot(p, at(beyond, 44.0)?, 4.0, role(ColorRole::Warning))?;
            }
        }
        if p.focus_within() {
            p.focus_ring(
                control,
                Shape::rounded(Length::new(p.metric(MetricRole::CornerRadius))?),
            )?;
        }
        if self.refused.is_some() {
            p.stroke_shape(
                Rect::from_size(p.size()),
                Shape::rounded(Length::new(p.metric(MetricRole::CornerRadius))?),
                Length::new(p.metric(MetricRole::FocusWidth))?,
                p.color(ColorRole::Error),
            )?;
        }
        Ok(())
    }
}
