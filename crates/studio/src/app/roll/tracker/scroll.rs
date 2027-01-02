//! Shared viewport for pattern and song time. Rows can move by part of a row.
//! Columns snap to their edges so the first editable field stays whole.
use super::*;
use Orientation::{Horizontal, Vertical};
use pert_ui::{Easing, Transition};
use pert_ui::{GeometryError, Orientation, ScrollbarGeometry, ScrollbarGrab, ScrollbarMetrics};
use std::time::Duration;

#[derive(Clone, Copy, Default)]
pub(super) struct Scroll {
    row: f64,
    pub left: usize,
    wheel_x: f32,
    glide: Option<(f64, Transition)>,
}

impl Scroll {
    pub fn follow(&mut self, tick: u64, step: TickSpan, rows: usize) {
        self.stop();
        self.row = (tick as f64 / step.as_u64() as f64 - (rows / 2) as f64).max(0.);
    }

    pub fn reveal(&mut self, row: usize, rows: usize) {
        self.stop();
        self.row = self
            .row
            .clamp((row + 1).saturating_sub(rows) as f64, row as f64);
    }

    pub fn limited(self, last: usize, max_left: usize) -> Self {
        Self {
            row: self.row.min(last as f64),
            left: self.left.min(max_left),
            ..self
        }
    }

    pub fn first(self) -> usize {
        self.row as usize
    }

    pub fn y(self, header: f32) -> f32 {
        header - self.row.fract() as f32 * ROW
    }

    pub fn shown(self, height: f32, count: usize) -> std::ops::Range<usize> {
        let visible = (self.row.fract() + f64::from(height) / f64::from(ROW)).ceil() as usize;
        self.first()..(self.first() + visible).min(count)
    }

    pub fn stop(&mut self) {
        self.glide = None;
    }

    pub fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        if let Some((target, motion)) = &mut self.glide {
            let remaining = motion.update(cx, 0.)?;
            self.row = (*target + f64::from(remaining)).max(0.);
            if remaining == 0. {
                self.stop();
            }
        }
        Ok(())
    }

    pub fn wheel(
        &mut self,
        delta: Point,
        cx: &EventContext,
        last: usize,
    ) -> Result<(), RuntimeError> {
        let shift = cx.modifiers().shift;
        // pert-ui reports 40 logical pixels per wheel notch. Keep fractional
        // touchpad motion, including systems that already rotate Shift+wheel.
        const NOTCH: f32 = 40.;
        if shift || delta.x().abs() > delta.y().abs() {
            let dx = if shift && delta.y() != 0. {
                delta.y()
            } else {
                delta.x()
            };
            self.wheel_x += dx / NOTCH;
            self.left = self
                .left
                .saturating_add_signed(self.wheel_x.trunc() as isize);
            self.wheel_x = self.wheel_x.fract();
        } else if delta.y() != 0. {
            let distance = 3. * f64::from(delta.y()) / f64::from(NOTCH);
            let goal = self.glide.map_or(self.row, |(target, _)| target);
            let target = (goal + distance).clamp(0., last as f64);
            // Animate the short distance, preserving precision far into a song.
            let mut motion =
                Transition::new((self.row - target) as f32, Duration::from_millis(100))?
                    .easing(Easing::EaseOut);
            motion.set_target(cx.now(), 0.)?;
            self.glide = Some((target, motion));
        }
        Ok(())
    }

    pub fn row(self) -> f64 {
        self.row
    }

    pub fn map(&mut self, row: f64, left: usize) {
        self.row = row;
        self.left = left;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Thumb {
    pub axis: Orientation,
    grab: ScrollbarGrab,
    pub start: Scroll,
}

#[derive(Default)]
pub(super) struct Bars {
    vertical: Option<ScrollbarGeometry>,
    horizontal: Option<ScrollbarGeometry>,
    column_width: f64,
}

impl Bars {
    pub fn new(
        size: Size,
        metrics: ScrollbarMetrics,
        header: f32,
        origin: Scroll,
        last: usize,
        columns: usize,
        max_left: usize,
    ) -> Result<Self, GeometryError> {
        let w = (size.width() - GUTTER - metrics.lane()).max(0.);
        let h = (size.height() - header).max(0.);
        // Keep the thumb size stable across columns of different widths.
        let column_width = f64::from(w) / columns.saturating_sub(max_left).max(1) as f64;
        let horizontal = ScrollbarGeometry::new(
            metrics,
            Rect::new(GUTTER, header, w, h)?,
            Horizontal,
            f64::from(w) + max_left as f64 * column_width,
            origin.left as f64 * column_width,
            0.,
        )?;
        let height = if horizontal.is_some() {
            (h - metrics.lane()).max(0.)
        } else {
            h
        };
        let vertical = ScrollbarGeometry::new(
            metrics,
            Rect::new(0., header, size.width(), height)?,
            Vertical,
            f64::from(height) + last as f64 * f64::from(ROW),
            origin.row * f64::from(ROW),
            0.,
        )?;
        Ok(Self {
            vertical,
            horizontal,
            column_width,
        })
    }

    fn bar(&self, axis: Orientation) -> Option<ScrollbarGeometry> {
        match axis {
            Horizontal => self.horizontal,
            Vertical => self.vertical,
        }
    }

    pub fn hit(&self, at: Point) -> Option<Orientation> {
        [Horizontal, Vertical]
            .into_iter()
            .find(|&axis| self.bar(axis).is_some_and(|bar| bar.track().contains(at)))
    }

    pub fn grab(&self, at: Point, start: Scroll) -> Option<Thumb> {
        let axis = self.hit(at)?;
        Some(Thumb {
            axis,
            grab: self.bar(axis)?.grab(at),
            start,
        })
    }

    pub fn drag(&self, thumb: Thumb, at: Point, origin: &mut Scroll) {
        if let Some(offset) = self
            .bar(thumb.axis)
            .and_then(|bar| bar.offset_for_pointer(at, thumb.grab))
        {
            match thumb.axis {
                Horizontal => origin.left = (offset / self.column_width).round() as usize,
                Vertical => origin.row = offset / f64::from(ROW),
            }
        }
    }

    pub fn paint(&self, p: &mut Painter, active: Option<Orientation>) {
        for axis in [Horizontal, Vertical] {
            if let Some(bar) = self.bar(axis) {
                p.fill_rect(bar.track(), p.color(ColorRole::SurfaceContainer));
                bar.paint(p, active == Some(axis));
            }
        }
    }
}
