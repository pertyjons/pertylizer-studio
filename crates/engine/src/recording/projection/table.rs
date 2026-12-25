use super::{AllocationBudget, FrameProjectionError, TickProjection, array_bytes};
use crate::quantities::ProjectionTickCount;
use crate::tempo::{MusicalTick, TempoError, TempoMap};
use crate::time::{FrameCount, PlanPosition, SampleTime, StreamAnchor};

#[must_use]
pub struct ProjectionTable {
    start: MusicalTick,
    positions: Box<[PlanPosition]>,
}
impl ProjectionTable {
    /// Certify and prepare a bounded forward-law inverse table over `[start, end]`
    /// off-thread (`TAKE-INV-004`). Every integer tick in the closed interval is
    /// verified nondecreasing under `tempo.position_of`.
    pub fn prepare_bounded(
        tempo: &TempoMap,
        start: MusicalTick,
        end: MusicalTick,
        max_ticks: ProjectionTickCount,
        max_bytes: crate::quantities::PreparedBytes,
    ) -> Result<Self, FrameProjectionError> {
        let count = Self::count(start, end, max_ticks)?;
        Self::prepare(
            tempo,
            start,
            count,
            AllocationBudget {
                occupied: crate::quantities::PreparedBytes::measured(0),
                limit: max_bytes,
            },
        )
    }
    pub(in crate::recording) fn count(
        start: MusicalTick,
        end: MusicalTick,
        limit: ProjectionTickCount,
    ) -> Result<usize, FrameProjectionError> {
        let count = end
            .as_u64()
            .checked_sub(start.as_u64())
            .and_then(|n| n.checked_add(1))
            .ok_or(FrameProjectionError::IntervalOverflow)?;
        if count > limit.get() {
            return Err(FrameProjectionError::TickBudget {
                required: ProjectionTickCount::measured(count),
                available: limit,
            });
        }
        let count = usize::try_from(count).map_err(|_| FrameProjectionError::IntervalOverflow)?;
        array_bytes::<PlanPosition>(count)?;
        Ok(count)
    }
    pub(in crate::recording) fn prepare(
        tempo: &TempoMap,
        start: MusicalTick,
        count: usize,
        budget: AllocationBudget,
    ) -> Result<Self, FrameProjectionError> {
        Self::enumerate(start, count, budget, |tick| tempo.position_of(tick))
    }
    // The production forward law and injected inversion tests use this same exhaustive pass.
    fn enumerate(
        start: MusicalTick,
        count: usize,
        budget: AllocationBudget,
        mut forward: impl FnMut(MusicalTick) -> Result<PlanPosition, TempoError>,
    ) -> Result<Self, FrameProjectionError> {
        let mut positions = budget.reserve::<PlanPosition>(count)?;
        for offset in 0..count {
            let tick = MusicalTick::new(
                start
                    .as_u64()
                    .checked_add(offset as u64)
                    .ok_or(FrameProjectionError::IntervalOverflow)?,
            );
            let position =
                forward(tick).map_err(|error| FrameProjectionError::Conversion { tick, error })?;
            if let Some(&previous) = positions.last()
                && position < previous
            {
                return Err(FrameProjectionError::Decreasing {
                    previous_tick: MusicalTick::new(tick.as_u64() - 1),
                    previous,
                    tick,
                    position,
                });
            }
            positions.push(position);
        }
        Ok(Self {
            start,
            positions: positions.into_boxed_slice(),
        })
    }
    pub fn len(&self) -> usize {
        self.positions.len()
    }
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
    pub fn lookup_time(
        &self,
        anchor: StreamAnchor,
        time: SampleTime,
    ) -> Result<TickProjection, FrameProjectionError> {
        let frames = time
            .as_u64()
            .checked_sub(anchor.time().as_u64())
            .ok_or(FrameProjectionError::OutsideMapping { time })?;
        let position = anchor.position().checked_add(FrameCount::new(frames))?;
        // Hold StreamAnchor's signed-difference limit as well as its forward-only rule.
        if anchor.time_of(position) != Some(time) {
            return Err(FrameProjectionError::OutsideMapping { time });
        }
        self.lookup(position)
    }
    pub fn lookup(&self, position: PlanPosition) -> Result<TickProjection, FrameProjectionError> {
        let Some((&first, &last)) = self.positions.first().zip(self.positions.last()) else {
            return Err(FrameProjectionError::OutsideTable { position });
        };
        if position < first || position > last {
            return Err(FrameProjectionError::OutsideTable { position });
        }
        let upper = self.positions.partition_point(|frame| *frame < position);
        // The range check proves upper exists; get keeps that proof explicit at access.
        let high = self
            .positions
            .get(upper)
            .copied()
            .ok_or(FrameProjectionError::OutsideTable { position })?;
        let selected = if let Some(low) = upper.checked_sub(1).and_then(|i| self.positions.get(i)) {
            if position.as_u64() - low.as_u64() <= high.as_u64() - position.as_u64() {
                *low
            } else {
                high
            }
        } else {
            high
        };
        // The lower candidate may be the *last* tick in a plateau. Resolve both tie laws.
        let earliest = self.positions.partition_point(|frame| *frame < selected);
        Ok(TickProjection {
            tick: MusicalTick::new(self.start.as_u64() + earliest as u64),
            error: selected.difference(position)?,
        })
    }
}

#[cfg(test)]
mod tests;
