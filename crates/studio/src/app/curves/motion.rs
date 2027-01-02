//! Shared by the horizontal Automation panel and vertical Tracker lanes.
use super::*;
use crate::components::drag::DragAxis;

pub(in crate::app) struct Motion {
    time: Option<DragAxis>,
    value: Option<DragAxis>,
    ticks: (f64, f64),
    levels: (f64, f64),
}

impl Motion {
    pub(super) fn new(
        points: &[Knot],
        handle: Handle,
        group: &Group,
        snap: TickSpan,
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
            time: None,
            value: None,
            ticks,
            levels,
        }
    }

    pub fn time(
        &mut self,
        start: f32,
        at: f32,
        ticks_per_pixel: f64,
        fine: bool,
        offset: f64,
    ) -> Option<f64> {
        if self.time.is_none() && (at - start).abs() < SLIP {
            return None;
        }
        let axis = self
            .time
            .get_or_insert_with(|| DragAxis::new(start, offset));
        Some(axis.advance(at, ticks_per_pixel, fine, self.ticks))
    }

    pub fn value(&mut self, start: f32, at: f32, span: f32, fine: bool, slip: f32) -> f32 {
        if self.value.is_none() && (at - start).abs() < slip {
            return 0.;
        }
        let axis = self.value.get_or_insert_with(|| DragAxis::new(start, 0.));
        axis.advance(at, 1. / f64::from(span), fine, self.levels) as f32
    }
}
