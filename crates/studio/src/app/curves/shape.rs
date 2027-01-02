//! The line between two points. It follows the renderer's curves, so that the picture
//! and the sound agree.
use super::Knot;
use perty_project::automation::{AutomationCurve, CurveStrength};

/// The parts that a bent segment is drawn in.
const PARTS: u8 = 24;

/// How far a segment has come, at `t` from its start to its end.
fn progress(curve: AutomationCurve, t: f64) -> f64 {
    match curve {
        AutomationCurve::Step => 0.,
        AutomationCurve::Linear => t,
        AutomationCurve::Exponential(strength) => {
            let bend = f64::from(strength.as_i8()) / 127.;
            if bend >= 0. {
                t.powf(1. + 3. * bend)
            } else {
                1. - (1. - t).powf(1. - 3. * bend)
            }
        }
        AutomationCurve::SCurve => t * t * (3. - 2. * t),
    }
}

pub(super) fn value(from: &Knot, to: &Knot, t: f64) -> f32 {
    let (from, to, curve) = (level(from), level(to), from.curve);
    from + (to - from) * progress(curve, t) as f32
}

pub(super) fn level(point: &Knot) -> f32 {
    point.value.as_normalized().as_f32()
}

/// The visible line as ticks and values. Nothing changes before the first point, and
/// the last value holds.
pub(super) fn trace(points: &[Knot], from: f64, to: f64) -> Vec<(f64, f32)> {
    let time = |point: &Knot| point.at.as_u64() as f64;
    let mut line = Vec::new();
    for pair in points.windows(2) {
        let [start, end] = pair else { continue };
        let (a, b) = (time(start), time(end));
        if b < from || a > to {
            continue;
        }
        let share = |at: f64| ((at - a) / (b - a)).clamp(0., 1.);
        let (first, last) = (share(from), share(to));
        let parts = match start.curve {
            AutomationCurve::Step | AutomationCurve::Linear => 1,
            _ => PARTS,
        };
        for part in 0..=parts {
            let t = first + (last - first) * f64::from(part) / f64::from(parts);
            line.push((a + (b - a) * t, value(start, end, t)));
        }
        if start.curve == AutomationCurve::Step && last >= 1. {
            line.push((b, level(end)));
        }
    }
    if let Some(last) = points.last()
        && time(last) <= to
    {
        line.push((time(last).max(from), level(last)));
        line.push((to, level(last)));
    }
    line
}

/// The visible line of a switch. The renderer turns it over where the value passes the
/// middle, whatever the shape between two points.
pub(super) fn switches(points: &[Knot], from: f64, to: f64) -> Vec<(f64, f32)> {
    let on = |value: f32| if value >= 0.5 { 1. } else { 0. };
    let mut turns = Vec::new();
    for (index, start) in points.iter().enumerate() {
        let a = start.at.as_u64() as f64;
        turns.push((a, on(level(start))));
        let Some(end) = points.get(index + 1) else {
            continue;
        };
        if start.curve == AutomationCurve::Step || on(level(start)) == on(level(end)) {
            continue;
        }
        // Every shape goes one way, so halving the segment finds the place.
        let (mut low, mut high) = (0., 1.);
        for _ in 0..24 {
            let middle = (low + high) / 2.;
            if on(value(start, end, middle)) == on(level(start)) {
                low = middle;
            } else {
                high = middle;
            }
        }
        turns.push((a + (end.at.as_u64() as f64 - a) * high, on(level(end))));
    }
    let mut line = Vec::new();
    for (index, &(at, value)) in turns.iter().enumerate() {
        let until = turns.get(index + 1).map_or(to, |next| next.0);
        if until >= from && at <= to {
            line.push((at.max(from), value));
            line.push((until.min(to), value));
        }
    }
    line
}

/// Range of pulls that keeps the bend within its signed strength.
pub(super) fn bend_room(from: &Knot, to: &Knot) -> (f64, f64) {
    let strength = match from.curve {
        AutomationCurve::Exponential(s) => f64::from(s.as_i8()) / 127.,
        _ => 0.,
    };
    let center = if level(to) >= level(from) {
        strength
    } else {
        -strength
    };
    ((center - 1.) / 2., (center + 1.) / 2.)
}

/// The curve after its middle moves up by `pull`, as a share of the plot's height.
/// A segment that holds or eases has no bend to pull.
pub(super) fn bent(from: &Knot, to: &Knot, pull: f32) -> AutomationCurve {
    let strength = match from.curve {
        AutomationCurve::Linear => 0,
        AutomationCurve::Exponential(strength) => strength.as_i8(),
        curve => return curve,
    };
    // A positive strength starts slowly, which lowers the middle of a rising segment.
    let pull = if level(to) >= level(from) {
        -pull
    } else {
        pull
    };
    let strength = (f32::from(strength) + pull * 2. * 127.)
        .round()
        .clamp(-127., 127.) as i8;
    match CurveStrength::try_from(strength) {
        Ok(strength) if strength.as_i8() != 0 => AutomationCurve::Exponential(strength),
        _ => AutomationCurve::Linear,
    }
}

/// Whether the segment has a bend that shows.
pub(super) fn bends(from: &Knot, to: &Knot) -> bool {
    matches!(
        from.curve,
        AutomationCurve::Linear | AutomationCurve::Exponential(_)
    ) && level(from) != level(to)
}

#[cfg(test)]
mod tests;
