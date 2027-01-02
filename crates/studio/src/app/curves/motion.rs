//! Shared by the horizontal Automation panel and vertical Tracker lanes.
use super::*;
use crate::components::drag::DragAxis;

pub(in crate::app) struct Motion {
    time: Axis,
    value: Axis,
}

struct Axis {
    drag: Option<DragAxis>,
    active: bool,
    limits: (f64, f64),
}

impl Axis {
    fn new(limits: (f64, f64)) -> Self {
        Self {
            drag: None,
            active: false,
            limits,
        }
    }

    fn advance(
        &mut self,
        start: f32,
        at: f32,
        scale: f64,
        fine: bool,
        slip: f32,
        offset: f64,
    ) -> f64 {
        let drag = self
            .drag
            .get_or_insert_with(|| DragAxis::new(start, offset));
        self.active |= (at - start).abs() >= slip;
        if self.active {
            drag.advance(at, scale, fine, self.limits)
        } else {
            // Remember each movement at its own sensitivity. A possible click
            // must neither move the point nor lose its offset at a limit.
            drag.advance(at, scale, fine, (f64::MIN, f64::MAX));
            0.
        }
    }
}

impl Motion {
    pub(super) fn new(
        points: &[Knot],
        handle: Handle,
        group: &Group,
        snap: &lane::Snap<'_>,
        end: TickSpan,
    ) -> Self {
        let (ticks, levels) = match handle {
            Handle::Knot(i) => {
                let origin = points[i].at.as_u64() as f64;
                let bound =
                    |at| lane::between(points, group, i, at, snap, end).as_u64() as f64 - origin;
                (
                    (bound(TickSpan::new(0)), bound(TickSpan::new(u64::MAX))),
                    lane::level_room(points, group),
                )
            }
            Handle::Bend(i) => ((0., 0.), shape::bend_room(&points[i], &points[i + 1])),
        };
        Self {
            time: Axis::new(ticks),
            value: Axis::new(levels),
        }
    }

    pub fn time(
        &mut self,
        start: f32,
        at: f32,
        ticks_per_pixel: f64,
        fine: bool,
        offset: f64,
    ) -> f64 {
        self.time
            .advance(start, at, ticks_per_pixel, fine, SLIP, offset)
    }

    pub fn value(&mut self, start: f32, at: f32, span: f32, fine: bool, slip: f32) -> f32 {
        self.value
            .advance(start, at, 1. / f64::from(span), fine, slip, 0.) as f32
    }
}
