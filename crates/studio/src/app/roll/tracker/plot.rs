//! Vertical automation. Layout, painting and pointer input share one tick transform.
mod gesture;
use super::*;
use crate::{
    app::curves::{BEND_SPAN, Handle, RowLane},
    views::module::curve_plot,
};
use pert_ui::{FillRule, PathBuilder};

const INSET: f32 = 8.;
pub(super) const LABEL: f32 = 84.;
pub(super) const END_MARGIN: f32 = ROW * 0.5;
const REACH: f32 = 7.;

#[derive(Default)]
pub(super) struct Interaction {
    clicks: pert_ui::ClickCounter,
    hover: Option<Point>,
    drag: Option<Pull>,
}

pub(super) struct Pull {
    pub(super) slot: usize,
    pub(super) handle: Handle,
    start: Point,
    grid: Grid,
    motion: crate::app::curves::Motion,
    pub(super) preview: RowLane,
}

#[derive(Clone, Copy)]
pub(super) struct Grid {
    top: f32,
    left: f32,
    width: f32,
    from: f64,
    to: f64,
    step: TickSpan,
}

impl Grid {
    pub(super) fn rows(self, top: f32, count: usize) -> std::ops::Range<usize> {
        let first = ((self.top - top) / ROW).floor() as usize;
        let end = ((self.y(self.to) - top) / ROW).ceil() as usize;
        first..end.min(count)
    }

    pub(super) fn includes(self, tick: f64) -> bool {
        (self.from..=self.to).contains(&tick)
    }
    fn new(t: &Tracker, bar: &Bar, x: f32, width: f32) -> Option<Self> {
        let width = width - LABEL - 2. * INSET;
        if width < 24. {
            return None;
        }
        let top = t.top(bar);
        // Grid ticks line up with the centres of their text rows.
        let half_row = t.spacing.as_u64() as f64 * 0.5;
        let from = t.tick(top).as_u64() as f64 - half_row;
        let end = bar.length.as_u64() as f64;
        let next = t.tick(t.shown(bar).end).as_u64() as f64;
        // Only the final page includes the boundary beyond the last row.
        let to = if next >= end { end } else { next - half_row };
        Some(Self {
            top: t.origin(bar).y(ROW),
            left: x + LABEL + INSET,
            width,
            from,
            to,
            step: t.spacing,
        })
    }

    fn y(self, tick: f64) -> f32 {
        self.top + ((tick - self.from) / self.step.as_u64() as f64) as f32 * ROW
    }

    pub(super) fn song(
        x: f32,
        width: f32,
        top: f32,
        from: f64,
        to: f64,
        step: TickSpan,
    ) -> Option<Self> {
        let width = width - LABEL - 2. * INSET;
        (width >= 24. && from <= to).then_some(Self {
            left: x + LABEL + INSET,
            width,
            top,
            from,
            to,
            step,
        })
    }

    pub(super) fn tick(self, y: f32) -> f64 {
        self.from + f64::from((y - self.top) / ROW) * self.step.as_u64() as f64
    }

    pub(super) fn level(self, x: f32) -> f32 {
        (x - self.left) / self.width
    }

    pub(super) fn contains(self, at: Point) -> bool {
        (self.left - INSET..self.left + self.width + INSET).contains(&at.x())
            && (self.top..=self.y(self.to)).contains(&at.y())
    }

    fn places(self, lane: &RowLane) -> impl Iterator<Item = (Handle, f32, f32)> + '_ {
        let span = f64::from(BEND_SPAN / ROW) * self.step.as_u64() as f64;
        lane.handles(self.from, self.to, span)
            .map(move |(h, t, v)| (h, self.left + self.width * v, self.y(t)))
    }

    pub(super) fn hit(self, lane: &RowLane, at: Point) -> Option<Handle> {
        self.places(lane)
            .map(|(h, x, y)| (h, (at.x() - x).hypot(at.y() - y)))
            .filter(|(_, d)| *d <= REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }

    pub(super) fn draw(
        self,
        p: &mut Painter,
        lane: &RowLane,
        hover: Option<Point>,
        held: Option<Handle>,
    ) -> Result<(), DrawError> {
        let accent = p.color(ColorRole::Primary);
        let shade = p.color(ColorRole::Outline).with_alpha(0.13)?;
        p.fill_rect(
            Rect::new(
                self.left,
                self.top,
                self.width,
                (self.y(self.to) - self.top).max(0.),
            )?,
            shade,
        );
        let line = lane
            .trace(self.from, self.to)
            .into_iter()
            .map(|(tick, v)| Point::new(self.left + self.width * v, self.y(tick)))
            .collect::<Result<Vec<_>, _>>()?;
        if let [first, .., last] = line.as_slice() {
            let mut path = PathBuilder::new().move_to(Point::new(self.left, first.y())?);
            for &at in &line {
                path = path.line_to(at);
            }
            let fill = path
                .line_to(Point::new(self.left, last.y())?)
                .close()
                .build()
                .map_err(DrawError::from)?;
            p.fill_path(&fill, FillRule::NonZero, accent.with_alpha(0.14)?)?;
            p.stroke_polyline(&line, StrokeStyle::new(Length::new(1.7)?), accent)?;
        }
        let hot = held.or_else(|| hover.and_then(|at| self.hit(lane, at)));
        for (h, x, y) in self.places(lane) {
            let place = Point::new(x, y)?;
            let active = hot == Some(h);
            match h {
                Handle::Knot(_) => curve_plot::handle(p, place, accent, active, held == Some(h))?,
                Handle::Bend(_) if hover.is_some() || held.is_some() => {
                    let radius = if active { 5. } else { 3.5 };
                    p.stroke_path(
                        &pert_ui::Path::circle(place, Length::new(radius)?)
                            .map_err(DrawError::from)?,
                        StrokeStyle::new(Length::new(1.5)?),
                        accent,
                    )?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Tracker {
    pub(in crate::app::roll) fn pulling(&self) -> bool {
        self.plot.drag.is_some()
    }

    fn pull_in(&self, slot: usize) -> Option<&Pull> {
        self.plot.drag.as_ref().filter(|drag| drag.slot == slot)
    }

    pub(super) fn plotted<'a>(&'a self, slot: usize, lane: &'a RowLane) -> &'a RowLane {
        self.pull_in(slot).map_or(lane, |drag| &drag.preview)
    }

    pub(super) fn label(&self, bar: &Bar, x: f32, width: f32, y: f32) -> (f32, Option<f64>) {
        let Some(grid) = Grid::new(self, bar, x, width) else {
            return (width, None);
        };
        let tick = self
            .plot
            .hover
            .filter(|_| !self.pulling())
            .filter(|at| grid.contains(*at) && (y..y + ROW).contains(&at.y()))
            .map(|at| grid.tick(at.y()));
        (LABEL, tick)
    }

    pub(super) fn paint_plots(&self, p: &mut Painter, bar: &Bar) -> Result<(), DrawError> {
        for (slot, lane, x, w) in self.visible_lanes() {
            let Some(grid) = Grid::new(self, bar, x, w) else {
                continue;
            };
            let hover = self.plot.hover.filter(|at| grid.contains(*at));
            let held = self.pull_in(slot).map(|drag| drag.handle);
            let area = Rect::new(x + LABEL, ROW, w - LABEL, grid.y(grid.to) - ROW)?;
            p.with_clip(area, |p| {
                grid.draw(p, self.plotted(slot, lane), hover, held)
            })?;
        }
        Ok(())
    }
}
