//! The overview maps the entire time extent independently of the visible ruler.
use super::*;

pub(crate) const MAP_HEIGHT: f32 = 30.;
pub(crate) const HEADER: f32 = MAP_HEIGHT + 24.;

pub(crate) struct Span {
    pub row: u32,
    pub start: f64,
    pub end: f64,
    pub color: Color,
    pub selected: bool,
}

struct Map {
    rect: Rect,
    axis: AxisMapping,
    first: f64,
    width: f64,
}

impl Map {
    fn new(g: Geometry) -> Result<Self, GeometryError> {
        let rect = Rect::new(g.body.x(), 0., g.body.width(), MAP_HEIGHT)?;
        let axis = AxisMapping::new(0., f64::from(rect.width()) / f64::from(g.columns))?;
        let (first, width) = g.window();
        Ok(Self {
            rect,
            axis,
            first,
            width,
        })
    }
    fn x(&self, column: f64) -> f32 {
        self.rect.x() + self.axis.pixel(column) as f32
    }
    fn time(&self, x: f32) -> f64 {
        self.axis.value(f64::from(x - self.rect.x()))
    }
    fn grab(&self, x: f32) -> f64 {
        let at = self.time(x);
        if (self.first..=self.first + self.width).contains(&at) {
            at - self.first
        } else {
            self.width / 2.
        }
    }
}

impl Geometry {
    pub fn overview(
        self,
        p: &mut Painter,
        spans: impl Iterator<Item = Span>,
        head: Option<f64>,
    ) -> Result<(), DrawError> {
        let map = Map::new(self)?;
        let ink = p.color(ColorRole::Muted);
        let accent = p.color(ColorRole::Primary);
        p.text("Overview", None, TextStyle::Micro)?
            .paint(p, Point::new(4., 7.)?, ink)?;
        p.fill_rect(
            Rect::new(2., MAP_HEIGHT + 2., self.body.x() - 5., 20.)?,
            p.color(ColorRole::SurfaceContainer),
        );
        p.text("Fit", None, TextStyle::Caption)?.paint(
            p,
            Point::new(8., MAP_HEIGHT + 3.)?,
            accent,
        )?;
        let h = (MAP_HEIGHT - 6.) / self.rows as f32;
        let scale = Rect::new(
            self.body.x(),
            MAP_HEIGHT,
            self.body.width(),
            HEADER - MAP_HEIGHT,
        )?;
        p.fill_rect(map.rect, p.color(ColorRole::SurfaceContainer));
        p.with_clip(
            Rect::new(self.body.x(), 0., self.body.width(), HEADER)?,
            |p| -> Result<(), DrawError> {
                for span in spans {
                    let x = map.x(span.start);
                    let width = (map.x(span.end) - x).max(1.);
                    let y = 3. + span.row as f32 * h;
                    p.fill_rect(
                        Rect::new(x, y, (width - 0.8).max(1.), (h - 1.).max(1.))?,
                        if span.selected {
                            p.color(ColorRole::OnSurface)
                        } else {
                            span.color
                        },
                    );
                    if span.selected {
                        let left = self.x(span.start).max(scale.x());
                        let right = self.x(span.end).min(scale.x() + scale.width());
                        if right > left {
                            p.fill_rect(Rect::new(left, HEADER - 2., right - left, 2.)?, accent);
                        }
                    }
                }
                let width = (map.axis.pixel(map.width) as f32)
                    .max(2.)
                    .min(map.rect.width());
                let left = map
                    .x(map.first)
                    .min(map.rect.x() + map.rect.width() - width);
                p.draw_shape(
                    Rect::new(left, 0., width, MAP_HEIGHT)?,
                    Shape::RECTANGLE,
                    ShapeStyle::fill(accent.scale_alpha(0.14)?)
                        .with_border(Length::from(1), accent),
                )?;
                if let Some(at) = head.filter(|t| (0. ..f64::from(self.columns)).contains(t)) {
                    p.fill_rect(
                        Rect::new(map.x(at), 0., 2., MAP_HEIGHT)?,
                        p.color(ColorRole::Error),
                    );
                }
                Ok(())
            },
        )
    }
}

#[derive(Clone, Copy)]
pub(super) struct Grab {
    before: Geometry,
    grip: Grip,
}

#[derive(Clone, Copy)]
enum Grip {
    Time(f64),
    Corner { press: Point, origin: View },
}

impl IntervalGrid {
    pub(super) fn overview_input(
        &mut self,
        cx: &EventContext,
        event: PointerEvent,
        follow: &pert_ui::Signal<bool>,
    ) -> Result<bool, RuntimeError> {
        let local = cx.to_local(event.position());
        if let Some(grab) = self.overview {
            let release = event.kind() == PointerKind::Release(PointerButton::Primary);
            if let Some(g) = self.get()
                && let Some(at) = local
                && (release || event.kind() == PointerKind::Move && !event.is_refresh())
            {
                let view = match grab.grip {
                    Grip::Time(offset) => View {
                        first: Map::new(g)?.time(at.x()) - offset,
                        ..g.view
                    },
                    Grip::Corner { press, origin } => Corner::new(g)?.pan(g, origin, press, at),
                };
                self.show(view)?;
                cx.invalidate(Invalidation::Paint);
            }
            if release {
                self.overview = None;
                cx.release_pointer();
                if self.view.get() != grab.before.view {
                    follow.set(false)?;
                }
            }
            return Ok(true);
        }
        if self.corner_map
            && !event.is_outside()
            && let (Some(at), Some(g)) = (local, self.get())
            && Corner::fits(g)
            && let PointerKind::Press(button) = event.kind()
        {
            let map = Corner::new(g)?;
            if map.area.contains(at) {
                if button == PointerButton::Primary {
                    let origin = map.centered(g, at);
                    cx.capture_pointer()?;
                    self.overview = Some(Grab {
                        before: g,
                        grip: Grip::Corner { press: at, origin },
                    });
                    self.show(origin)?;
                    cx.invalidate(Invalidation::Paint);
                }
                return Ok(true);
            }
        }
        if event.kind() != PointerKind::Press(PointerButton::Primary) || event.is_outside() {
            return Ok(false);
        }
        let (Some(at), Some(g)) = (local, self.get()) else {
            return Ok(false);
        };
        if at.x() < g.body.x() && (MAP_HEIGHT..HEADER).contains(&at.y()) {
            self.show(View {
                first: 0.,
                scale: f64::from(g.window) / f64::from(g.columns),
                ..g.view
            })?;
            follow.set(false)?;
            cx.invalidate(Invalidation::Paint);
            return Ok(true);
        }
        let map = Map::new(g)?;
        if !map.rect.contains(at) {
            return Ok(false);
        }
        if map.width < f64::from(g.columns) {
            cx.capture_pointer()?;
            let offset = map.grab(at.x());
            self.overview = Some(Grab {
                before: g,
                grip: Grip::Time(offset),
            });
            self.show(View {
                first: map.time(at.x()) - offset,
                ..g.view
            })?;
            cx.invalidate(Invalidation::Paint);
        }
        Ok(true)
    }
    pub(super) fn finish_overview(
        &mut self,
        cx: &EventContext,
        key: KeyCode,
    ) -> Result<bool, RuntimeError> {
        let Some(grab) = self.overview else {
            return Ok(false);
        };
        if key == KeyCode::Escape {
            self.show(grab.before.view)?;
            self.overview = None;
            cx.release_pointer();
            cx.invalidate(Invalidation::Paint);
        }
        Ok(true)
    }
}

/// A second overview with both axes. Coordinates are normalized over the
/// complete sheet, including pitches outside the current vertical window.
struct Corner {
    area: Rect,
    window: Rect,
}

impl Corner {
    fn fits(g: Geometry) -> bool {
        g.body.width() >= 104. && g.body.height() >= 48.
    }

    fn new(g: Geometry) -> Result<Self, GeometryError> {
        let body = g.body;
        let area = crate::components::corner_area(body)?;
        let (x, y, width, height) = (area.x(), area.y(), area.width(), area.height());
        let (first, span) = g.window();
        let columns = f64::from(g.columns);
        let full = g.rows as f32 * g.height;
        let w = (width * (span / columns) as f32).clamp(3., width);
        let h = (height * body.height() / full).clamp(3., height);
        let left = if columns > span {
            (first / (columns - span)) as f32 * (width - w)
        } else {
            0.
        };
        let top = if full > body.height() {
            g.view.down / (full - body.height()) * (height - h)
        } else {
            0.
        };
        Ok(Self {
            area,
            window: Rect::new(x + left, y + top, w, h)?,
        })
    }

    fn centered(&self, g: Geometry, at: Point) -> View {
        if self.window.contains(at) {
            return g.view;
        }
        let (_, span) = g.window();
        let columns = f64::from(g.columns);
        let full = g.rows as f32 * g.height;
        let first = f64::from((at.x() - self.area.x()) / self.area.width()) * columns - span / 2.;
        let down = (at.y() - self.area.y()) / self.area.height() * full - g.body.height() / 2.;
        View {
            first: first.clamp(0., (columns - span).max(0.)),
            down: down.clamp(0., (full - g.body.height()).max(0.)),
            ..g.view
        }
    }

    // Work from the exact initial view so pressing without moving doesn't
    // shift a long pattern by rounding its origin through a screen pixel.
    fn pan(&self, g: Geometry, mut origin: View, press: Point, at: Point) -> View {
        let dx = self.area.width() - self.window.width();
        let dy = self.area.height() - self.window.height();
        if dx > 0. {
            origin.first += f64::from(at.x() - press.x()) / f64::from(dx)
                * (f64::from(g.columns) - g.window().1);
        }
        if dy > 0. {
            origin.down += (at.y() - press.y()) / dy * (g.rows as f32 * g.height - g.body.height());
        }
        origin
    }
}

impl Geometry {
    pub fn corner_contains(self, at: Point) -> bool {
        Corner::fits(self) && Corner::new(self).is_ok_and(|map| map.area.contains(at))
    }

    pub fn paint_corner(
        self,
        p: &mut Painter,
        spans: impl Iterator<Item = Span>,
        head: Option<f64>,
    ) -> Result<(), DrawError> {
        if !Corner::fits(self) {
            return Ok(());
        }
        let map = Corner::new(self)?;
        let area = map.area;
        let accent = p.color(ColorRole::Primary);
        let row_height = area.height() / self.rows as f32;
        let x = |column: f64| area.x() + area.width() * (column / f64::from(self.columns)) as f32;
        p.draw_shape(
            area,
            Shape::RECTANGLE,
            ShapeStyle::fill(p.color(ColorRole::SurfaceContainer))
                .with_border(Length::from(1), p.color(ColorRole::Outline)),
        )?;
        p.with_clip(area, |p| -> Result<(), DrawError> {
            for row in (0..self.rows).rev().step_by(12) {
                let y = area.y() + (row as f32 + 0.5) * row_height;
                p.fill_rect(
                    Rect::new(area.x(), y, area.width(), 1.)?,
                    p.color(ColorRole::Outline).scale_alpha(0.16)?,
                );
            }
            for note in spans {
                let left = x(note.start);
                let height = (row_height * 0.7).clamp(2., 5.);
                let y = area.y() + (note.row as f32 + 0.5) * row_height - height / 2.;
                p.fill_rect(
                    Rect::new(left, y, (x(note.end) - left - 0.5).max(2.), height)?,
                    p.color(if note.selected {
                        ColorRole::Warning
                    } else {
                        ColorRole::OnSurface
                    }),
                );
            }
            p.draw_shape(
                map.window,
                Shape::RECTANGLE,
                ShapeStyle::fill(accent.scale_alpha(0.24)?).with_border(Length::from(2), accent),
            )?;
            if let Some(head) = head {
                p.fill_rect(
                    Rect::new(x(head), area.y(), 2., area.height())?,
                    p.color(ColorRole::Error),
                );
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
