//! Frozen construction/observation from 3a311dea; caller adaptation only.
use super::*;
use std::collections::BTreeMap;
/// Off-thread observed-point ordering, including non-adjacent lookahead.
#[derive(Default)]
#[must_use]
pub(crate) struct ClockSamples(BTreeMap<ProjectClockPoint, ProjectClockSeconds>);
impl ClockSamples {
    pub(crate) fn get(&self, point: ProjectClockPoint) -> Option<ProjectClockSeconds> {
        self.0.get(&point).copied()
    }
    #[must_use]
    pub(crate) fn record(&mut self, point: ProjectClockPoint, value: ProjectClockSeconds) -> bool {
        if let Some(previous) = self.0.get(&point) {
            return *previous == value;
        }
        if self
            .0
            .range(..point)
            .next_back()
            .is_some_and(|(_, previous)| previous.as_f64() >= value.as_f64())
            || self
                .0
                .range(point..)
                .next()
                .is_some_and(|(_, next)| value.as_f64() >= next.as_f64())
        {
            return false;
        }
        self.0.insert(point, value);
        true
    }
}

pub(super) fn prepare(
    document: &ProjectDocument,
    capacity: NoteClockSegmentCount,
) -> Result<PreparedProjectNoteClock, NoteClockError> {
    let transport = &document.data().transport;
    let baseline_needed = transport
        .tempo_changes
        .first()
        .is_none_or(|change| change.at.as_u64() != 0);
    let count = transport
        .tempo_changes
        .len()
        .checked_add(usize::from(baseline_needed))
        .ok_or(NoteClockError::CountOverflow)?;
    if count > capacity.get() {
        return Err(NoteClockError::Capacity {
            required: NoteClockSegmentCount::new(count),
            capacity,
        });
    }
    let zero = ProjectClockPoint::at_tick(SignedSongTick::new(0))?;
    let mut points = Vec::with_capacity(count);
    if baseline_needed {
        points.push((zero, transport.default_tempo, TempoShape::Step));
    }
    for change in &transport.tempo_changes {
        points.push((
            ProjectClockPoint::at_tick(change.at.into())?,
            change.bpm,
            change.shape,
        ));
    }
    let mut segments: Vec<Segment> = Vec::with_capacity(count);
    for (index, &(start, bpm, shape)) in points.iter().enumerate() {
        let seconds = if let Some(previous) = segments.last() {
            ProjectClockSeconds::checked(previous.seconds.0 + previous.seconds_from(start), start)?
        } else {
            ProjectClockSeconds(0.0)
        };
        let ramp = if shape == TempoShape::LinearPeriod {
            points
                .get(index + 1)
                .map(|&(end, end_bpm, _)| (end, end_bpm))
        } else {
            None
        };
        segments.push(Segment {
            start,
            bpm,
            seconds,
            ramp,
        });
    }
    Ok(PreparedProjectNoteClock {
        baseline: transport.default_tempo,
        segments,
    })
}
