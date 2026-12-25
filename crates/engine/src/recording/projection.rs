//! Shared finite forward-law certification and nearest-frame projection.
//! Preparation is cold. This mathematics certifies no source/session/project
//! provenance: each note or PCM consumer must validate its own retained binding.
mod table;
use crate::{
    quantities::{PreparedBytes, ProjectionTickCount},
    recording::CaptureError,
    tempo::{MusicalTick, TempoError},
    time::{FrameDelta, PlanPosition, SampleTime, TimeError},
};
pub use table::ProjectionTable;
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

/// Both allocations check requested and granted capacity against the same aggregate law.
#[derive(Clone, Copy)]
pub(in crate::recording) struct AllocationBudget {
    pub(in crate::recording) occupied: PreparedBytes,
    pub(in crate::recording) limit: PreparedBytes,
}
impl AllocationBudget {
    pub(in crate::recording) fn check<T>(
        self,
        capacity: usize,
    ) -> Result<(), FrameProjectionError> {
        let required =
            PreparedBytes::measured(add_bytes(self.occupied.get(), array_bytes::<T>(capacity)?)?);
        if required > self.limit {
            return Err(CaptureError::ByteBudget {
                required,
                available: self.limit,
            }
            .into());
        }
        Ok(())
    }
    pub(in crate::recording) fn reserve<T>(
        self,
        count: usize,
    ) -> Result<Vec<T>, FrameProjectionError> {
        self.check::<T>(count)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| CaptureError::Allocation)?;
        self.check::<T>(values.capacity())?;
        Ok(values)
    }
}

fn add_bytes(left: u64, right: u64) -> Result<u64, FrameProjectionError> {
    left.checked_add(right)
        .ok_or_else(|| CaptureError::LayoutOverflow.into())
}
fn array_bytes<T>(count: usize) -> Result<u64, FrameProjectionError> {
    count
        .checked_mul(size_of::<T>())
        .filter(|bytes| *bytes <= isize::MAX as usize)
        .and_then(|bytes| u64::try_from(bytes).ok())
        .ok_or_else(|| CaptureError::LayoutOverflow.into())
}

#[derive(Debug, PartialEq, Error)]
pub enum FrameProjectionError {
    #[error(transparent)]
    Storage(#[from] CaptureError),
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
    #[error("time {time} is outside the retained projection mapping")]
    OutsideMapping { time: SampleTime },
    #[error("position {position} is outside the certified frame range")]
    OutsideTable { position: PlanPosition },
}
