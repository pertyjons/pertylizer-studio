//! Frozen TempoMap constructor from def62953; caller/type/visibility adapters only.
use super::*;
pub(super) fn construct(
    initial: Bpm,
    changes: &[TempoChange],
    sample_rate: SampleRate,
) -> Result<TempoMap, TempoError> {
    let mut previous: Option<MusicalTick> = None;
    for (index, change) in changes.iter().enumerate() {
        if let Some(previous_tick) = previous
            && change.tick() <= previous_tick
        {
            return Err(TempoError::ChangesOutOfOrder {
                index,
                tick: change.tick(),
                previous: previous_tick,
            });
        }
        if change.tick().as_u64() > EXACT_INTEGER_LIMIT {
            return Err(TempoError::PositionNotExactlyRepresentable {
                tick: change.tick(),
            });
        }
        previous = Some(change.tick());
    }

    let mut points: Vec<TempoChange> = Vec::with_capacity(changes.len() + 1);
    if changes.first().map(|change| change.tick()) != Some(MusicalTick::ZERO) {
        points.push(TempoChange::step(MusicalTick::ZERO, initial));
    }
    points.extend_from_slice(changes);

    let mut segments: Vec<Segment> = Vec::with_capacity(points.len());
    let mut seconds = 0.0_f64;
    for (index, point) in points.iter().enumerate() {
        let next = points.get(index + 1);
        // ADR-0049 clause 4. A ramp needs a change after it to have a destination at
        // all, so the last point is a step whatever it declared.
        let ramp = match (point.is_ramp(), next) {
            (true, Some(next)) => Some(RampEnd {
                end_tick: next.tick().as_u64(),
                end_bpm: next.bpm(),
            }),
            _ => None,
        };
        let segment = Segment {
            start_tick: point.tick().as_u64(),
            bpm: point.bpm(),
            start_seconds: seconds,
            ramp,
        };
        segments.push(segment);
        if let Some(next) = next {
            // Clause 2: the prefix is this same expression evaluated at the segment's
            // own end, never a separately derived trapezoid, so a boundary cannot
            // disagree with a query just inside the segment.
            seconds += segment_seconds(&segment, next.tick().as_u64());
        }
    }

    Ok(TempoMap {
        segments,
        sample_rate,
    })
}
