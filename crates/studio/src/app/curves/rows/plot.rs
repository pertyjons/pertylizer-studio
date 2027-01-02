//! The same points and interpolation as the Automation panel, in pattern ticks.
use super::*;
use lane::Snap;

impl RowLane {
    pub fn with_end(&self, end: TickSpan) -> Self {
        Self {
            end: end.min(self.end),
            ..self.clone()
        }
    }
    pub fn readout(&self, tick: f64) -> Option<String> {
        let points = &self.lane.points;
        let next = points.partition_point(|p| p.at.as_u64() as f64 <= tick);
        let before = points.get(next.checked_sub(1)?)?;
        let level = match points.get(next) {
            Some(after) => {
                let from = before.at.as_u64();
                let whole = (after.at.as_u64() - from) as f64;
                shape::value(before, after, (tick - from as f64) / whole)
            }
            None => shape::level(before),
        };
        Some(
            self.scale
                .tracker_value(if self.stepped() { level.round() } else { level }),
        )
    }

    /// Include the preceding point when the first segment enters from above.
    fn first_segment(&self, from: f64) -> usize {
        self.lane
            .points
            .partition_point(|p| (p.at.as_u64() as f64) < from)
            .saturating_sub(1)
    }

    pub fn trace(&self, from: f64, to: f64) -> Vec<(f64, f32)> {
        let trace = if self.stepped() {
            shape::switches
        } else {
            shape::trace
        };
        // Keep both neighbours for segments crossing the viewport.
        let points = &self.lane.points;
        let start = self.first_segment(from);
        let end = points.partition_point(|p| p.at.as_u64() as f64 <= to);
        trace(&points[start..(end + 1).min(points.len())], from, to)
    }

    pub fn handles(
        &self,
        from: f64,
        to: f64,
        min_span: f64,
    ) -> impl Iterator<Item = (Handle, f64, f32)> + '_ {
        let points = &self.lane.points;
        let first = self.first_segment(from);
        points
            .iter()
            .enumerate()
            .skip(first)
            .take_while(move |(_, p)| p.at.as_u64() as f64 <= to)
            .flat_map(move |(i, p)| {
                let at = p.at.as_u64() as f64;
                let knot = (at >= from).then(|| (Handle::Knot(i), at, shape::level(p)));
                let bend = points.get(i + 1).and_then(|next| {
                    let span = (next.at.as_u64() - p.at.as_u64()) as f64;
                    let mid = at + span / 2.;
                    (!self.stepped()
                        && span >= min_span
                        && (from..=to).contains(&mid)
                        && shape::bends(p, next))
                    .then(|| (Handle::Bend(i), mid, shape::value(p, next, 0.5)))
                });
                knot.into_iter().chain(bend)
            })
    }

    pub fn add_point(&self, tick: f64, step: TickSpan, level: f32) -> Edit {
        let at = Snap { step, bars: None }.nearest(tick).min(self.end);
        let mut points = self.lane.points.clone();
        let Err(index) = points.binary_search_by_key(&at, |p| p.at) else {
            return Err("There is already a point at this time".into());
        };
        let curve = lane::shape_after(&points[..index], self.stepped());
        let value = self.scale.value(level)?;
        points.insert(index, Knot { at, value, curve });
        self.save(&points)
    }

    pub fn remove_point(&self, index: usize) -> Edit {
        let mut points = self.lane.points.clone();
        if index >= points.len() {
            return Err("Select the point again".into());
        }
        points.remove(index);
        self.save(&points)
    }

    pub fn motion(&self, handle: Handle, step: TickSpan) -> Motion {
        let (Handle::Knot(index) | Handle::Bend(index)) = handle;
        Motion::new(
            &self.lane.points,
            handle,
            &Group::from([index]),
            &Snap { step, bars: None },
            self.end,
        )
    }

    /// Apply the accumulated movement to the original points.
    pub fn preview(
        &self,
        handle: Handle,
        ticks: f64,
        step: TickSpan,
        pull: f32,
    ) -> Result<Self, Error> {
        let mut preview = self.clone();
        let points = &mut preview.lane.points;
        match handle {
            Handle::Knot(i) => {
                let origin = self.lane.points.get(i).ok_or("Select the point again")?;
                let group = Group::from([i]);
                let time = if ticks == 0. {
                    origin.at
                } else {
                    let snap = Snap { step, bars: None };
                    let wanted = snap.nearest(origin.at.as_u64() as f64 + ticks);
                    lane::between(points, &group, i, wanted, &snap, self.end)
                };
                let point = &mut points[i];
                point.at = time;
                if pull != 0. {
                    point.value = self.scale.value(shape::level(origin) + pull)?;
                }
            }
            Handle::Bend(_) if pull == 0. => {}
            Handle::Bend(i) => {
                let next = *points.get(i + 1).ok_or("Select the bend again")?;
                let point = &mut points[i];
                point.curve = shape::bent(point, &next, pull);
            }
        }
        Ok(preview)
    }

    pub fn finish(&self, preview: &Self) -> Edit {
        self.save(&preview.lane.points)
    }
}
