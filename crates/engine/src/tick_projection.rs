//! The nearest musical tick of a frame, from a table of the tempo map's own answers.
use crate::{
    quantities::{PreparedBytes, ProjectionTickCount},
    tempo::{MusicalTick, TempoError, TempoMap},
    time::{FrameDelta, PlanPosition, TimeError},
};
use thiserror::Error;

/// A nearest musical tick and its signed forward-frame error, before grid snapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct TickProjection {
    tick: MusicalTick,
    error: FrameDelta,
}
impl TickProjection {
    pub const fn tick(self) -> MusicalTick {
        self.tick
    }
    pub const fn error(self) -> FrameDelta {
        self.error
    }
}

#[derive(Debug, PartialEq, Error)]
pub enum FrameProjectionError {
    #[error("the projection needs {required}, more than its budget {available}")]
    ByteBudget {
        required: PreparedBytes,
        available: PreparedBytes,
    },
    #[error("the projection could not be allocated")]
    Allocation,
    #[error(transparent)]
    Time(#[from] TimeError),
    #[error("projection interval count or layout cannot be represented")]
    IntervalOverflow,
    #[error("projection requires {required}, exceeding max_projection_ticks {available}")]
    TickBudget {
        required: ProjectionTickCount,
        available: ProjectionTickCount,
    },
    #[error("tempo conversion failed at {tick}: {error}")]
    Conversion {
        tick: MusicalTick,
        error: TempoError,
    },
    #[error("tempo position decreases from {previous_tick} ({previous}) to {tick} ({position})")]
    Decreasing {
        previous_tick: MusicalTick,
        previous: PlanPosition,
        tick: MusicalTick,
        position: PlanPosition,
    },
    #[error("position {position} is outside the certified frame range")]
    OutsideTable { position: PlanPosition },
}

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
        max_bytes: PreparedBytes,
    ) -> Result<Self, FrameProjectionError> {
        let count = end
            .as_u64()
            .checked_sub(start.as_u64())
            .and_then(|n| n.checked_add(1))
            .ok_or(FrameProjectionError::IntervalOverflow)?;
        if count > max_ticks.get() {
            return Err(FrameProjectionError::TickBudget {
                required: ProjectionTickCount::measured(count),
                available: max_ticks,
            });
        }
        let required = count
            .checked_mul(size_of::<PlanPosition>() as u64)
            .map(PreparedBytes::measured)
            .ok_or(FrameProjectionError::IntervalOverflow)?;
        if required > max_bytes {
            return Err(FrameProjectionError::ByteBudget {
                required,
                available: max_bytes,
            });
        }
        let count = usize::try_from(count).map_err(|_| FrameProjectionError::IntervalOverflow)?;
        Self::enumerate(start, count, |tick| tempo.position_of(tick))
    }
    // The production forward law and injected inversion tests use this same exhaustive pass.
    fn enumerate(
        start: MusicalTick,
        count: usize,
        mut forward: impl FnMut(MusicalTick) -> Result<PlanPosition, TempoError>,
    ) -> Result<Self, FrameProjectionError> {
        let mut positions = Vec::new();
        positions
            .try_reserve_exact(count)
            .map_err(|_| FrameProjectionError::Allocation)?;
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
