//! Cold immutable mathematical mapping. No caller-supplied tempo alone proves
//! an Application revision or the tempo used to compile an installed plan.
#[cfg(test)]
mod tests;
use super::{PcmCaptureError, PcmCaptureRequest, PreparedPcmCapture, add_bytes, array_bytes};
use crate::{
    quantities::{PreparedBytes, ProjectionTickCount},
    recording::projection::{
        AllocationBudget, FrameProjectionError, ProjectionTable, TickProjection,
    },
    tempo::{TempoMap, projection::ProjectionInterval},
    time::{PlanPosition, SampleTime, StreamAnchor},
};

#[must_use]
pub struct PcmProjectionInput {
    tempo: TempoMap,
    interval: ProjectionInterval,
}
impl PcmProjectionInput {
    pub fn new(tempo: TempoMap, interval: ProjectionInterval) -> Self {
        Self { tempo, interval }
    }
}

/// The original nominal input frame and its independently reported tick/error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PcmEndpoint {
    nominal: SampleTime,
    projected: TickProjection,
}
impl PcmEndpoint {
    pub const fn nominal(self) -> SampleTime {
        self.nominal
    }
    pub const fn projected(self) -> TickProjection {
        self.projected
    }
}

pub(super) struct PcmProjection {
    tempo: TempoMap,
    interval: ProjectionInterval,
    table: ProjectionTable,
    start: PcmEndpoint,
    end: PcmEndpoint,
    bytes: PreparedBytes,
}
impl PcmProjection {
    pub(super) fn layout(
        tempo: &TempoMap,
        interval: ProjectionInterval,
        request: PcmCaptureRequest,
        max_ticks: ProjectionTickCount,
    ) -> Result<(usize, u64), PcmCaptureError> {
        if tempo.sample_rate() != request.format.rate {
            return Err(PcmCaptureError::ProjectionRate);
        }
        let count = ProjectionTable::count(interval.start(), interval.end(), max_ticks)?;
        let fixed = add_bytes(
            u64::try_from(size_of::<Self>()).map_err(|_| super::CaptureError::LayoutOverflow)?,
            u64::try_from(tempo.bytes_held()).map_err(|_| super::CaptureError::LayoutOverflow)?,
        )?;
        Ok((count, fixed))
    }
    pub(super) fn prepare(
        input: PcmProjectionInput,
        request: PcmCaptureRequest,
        max_ticks: ProjectionTickCount,
        occupied: PreparedBytes,
        limit: PreparedBytes,
    ) -> Result<Self, PcmCaptureError> {
        let (count, fixed) = Self::layout(&input.tempo, input.interval, request, max_ticks)?;
        let budget = AllocationBudget {
            occupied: PreparedBytes::measured(add_bytes(occupied.get(), fixed)?),
            limit,
        };
        let table = ProjectionTable::prepare(&input.tempo, input.interval.start(), count, budget)?;
        let start = PcmEndpoint {
            nominal: request.start,
            projected: table.lookup_time(request.anchor, request.start)?,
        };
        let end = PcmEndpoint {
            nominal: request.end,
            projected: table.lookup_time(request.anchor, request.end)?,
        };
        let bytes =
            PreparedBytes::measured(add_bytes(fixed, array_bytes::<PlanPosition>(table.len())?)?);
        Ok(Self {
            tempo: input.tempo,
            interval: input.interval,
            table,
            start,
            end,
            bytes,
        })
    }
    pub(super) const fn bytes(&self) -> PreparedBytes {
        self.bytes
    }
}

/// Allocation-free borrowed access to already charged capture/map storage.
/// This view is mathematical evidence and grants no canonical commit authority.
#[must_use]
pub struct PcmProjectionView<'a> {
    capture: &'a PreparedPcmCapture,
    projection: &'a PcmProjection,
}
impl<'a> PcmProjectionView<'a> {
    pub(super) const fn new(
        capture: &'a PreparedPcmCapture,
        projection: &'a PcmProjection,
    ) -> Self {
        Self {
            capture,
            projection,
        }
    }
    pub const fn start(&self) -> PcmEndpoint {
        self.projection.start
    }
    pub const fn end(&self) -> PcmEndpoint {
        self.projection.end
    }
    pub const fn interval(&self) -> ProjectionInterval {
        self.projection.interval
    }
    pub const fn tempo(&self) -> &TempoMap {
        &self.projection.tempo
    }
    pub fn anchor(&self) -> StreamAnchor {
        self.capture.storage.anchor
    }
    pub fn samples(&self) -> &[f32] {
        self.capture.qualified_samples()
    }
    /// Project another retained nominal timestamp through the same certified table.
    pub fn project(&self, time: SampleTime) -> Result<PcmEndpoint, PcmCaptureError> {
        if time < self.capture.window().start() || time > self.capture.window().end() {
            return Err(FrameProjectionError::OutsideMapping { time }.into());
        }
        Ok(PcmEndpoint {
            nominal: time,
            projected: self.projection.table.lookup_time(self.anchor(), time)?,
        })
    }
}
