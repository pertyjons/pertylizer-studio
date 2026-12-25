//! Off-thread, whole-batch interval projection through one owned tempo map.
//! This is neither event admission nor a seek, loop or publication operation.

use thiserror::Error;

use super::{MusicalTick, TempoError, TempoMap, TempoStorageError, storage};
#[path = "projection_storage.rs"]
mod projection_storage;
use crate::{quantities::SampleRate, time::PlanPosition};
pub use projection_storage::{IntervalProjectionStorageQuote, ProjectionPointCount};

/// Positive absolute source interval. The recording interval is feature-gated
/// with simulated ingress; projection must also work without that feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProjectionInterval {
    start: MusicalTick,
    end: MusicalTick,
}
impl ProjectionInterval {
    pub fn new(start: MusicalTick, end: MusicalTick) -> Result<Self, InvalidProjectionInterval> {
        if start >= end {
            return Err(InvalidProjectionInterval);
        }
        Ok(Self { start, end })
    }
    pub const fn start(self) -> MusicalTick {
        self.start
    }
    pub const fn end(self) -> MusicalTick {
        self.end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a projection interval must end after its start")]
pub struct InvalidProjectionInterval;

macro_rules! count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[must_use]
        pub struct $name(usize);
        impl $name {
            pub const fn new(value: usize) -> Self {
                Self(value)
            }
            pub const fn get(self) -> usize {
                self.0
            }
        }
    };
}
count!(ProjectionInputCount);
count!(ProjectionWork);
count!(ProjectionInputIndex);

/// Declared preparation bounds; work units are not CPU/latency measurements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProjectionLimits {
    pub inputs: ProjectionInputCount,
    pub work: ProjectionWork,
}

/// Caller payloads are opaque: Core does not inspect identity or source intent.
#[derive(Debug)]
#[must_use]
pub enum IntervalProjectionInput<T> {
    Interval {
        interval: ProjectionInterval,
        payload: T,
    },
    /// Already suppressed upstream; no musical point is queried.
    Omitted(T),
}

/// Positive in both musical and frame time. The payload's timing is not the
/// effective frame pair; use start()/end() for that.
///
/// ```compile_fail
/// use perty_engine::{tempo::projection::ProjectedInterval, time::PlanPosition};
/// fn source_is_not_a_frame<T>(note: &ProjectedInterval<T>) {
///     let _: PlanPosition = note.musical_interval().start();
/// }
/// ```
#[derive(Debug)]
#[must_use]
pub struct ProjectedInterval<T> {
    interval: ProjectionInterval,
    start: PlanPosition,
    end: PlanPosition,
    payload: T,
}
impl<T> ProjectedInterval<T> {
    pub const fn musical_interval(&self) -> ProjectionInterval {
        self.interval
    }
    pub const fn start(&self) -> PlanPosition {
        self.start
    }
    pub const fn end(&self) -> PlanPosition {
        self.end
    }
    pub const fn payload(&self) -> &T {
        &self.payload
    }
}

/// Positive musical input whose two endpoints round to one frame. No reference
/// or event is issued; the complete source interval and payload stay available.
///
/// ```compile_fail
/// use perty_engine::tempo::projection::{CollapsedInterval, ProjectedInterval};
/// fn cannot_emit_a_collapsed_interval<T>(note: CollapsedInterval<T>) {
///     let _: ProjectedInterval<T> = note;
/// }
/// ```
#[derive(Debug)]
#[must_use]
pub struct CollapsedInterval<T> {
    interval: ProjectionInterval,
    position: PlanPosition,
    payload: T,
}
impl<T> CollapsedInterval<T> {
    pub const fn musical_interval(&self) -> ProjectionInterval {
        self.interval
    }
    pub const fn position(&self) -> PlanPosition {
        self.position
    }
    pub const fn payload(&self) -> &T {
        &self.payload
    }
}

#[derive(Debug)]
#[must_use]
pub enum IntervalProjectionDisposition<T> {
    Interval(ProjectedInterval<T>),
    Collapsed(CollapsedInterval<T>),
    Omitted(T),
}

/// One coherent projected batch and its exact mapping authority. No fragment
/// merge or alternate-map constructor is provided. Additional inputs require a
/// fresh complete projection so cross-input order is checked again.
#[derive(Debug)]
#[must_use]
pub struct PreparedIntervalProjection<T> {
    tempo: TempoMap,
    dispositions: Vec<IntervalProjectionDisposition<T>>,
    work: ProjectionWork,
}
impl<T> PreparedIntervalProjection<T> {
    pub const fn tempo_map(&self) -> &TempoMap {
        &self.tempo
    }
    pub const fn sample_rate(&self) -> SampleRate {
        self.tempo.sample_rate()
    }
    pub fn dispositions(&self) -> &[IntervalProjectionDisposition<T>] {
        &self.dispositions
    }
    /// Newly owned disposition backing; retained map and nested payloads are separate.
    pub fn disposition_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, TempoStorageError> {
        storage::bytes::<IntervalProjectionDisposition<T>>(self.dispositions.capacity())
    }
    pub const fn work(&self) -> ProjectionWork {
        self.work
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionOrderInversion {
    pub earlier_tick: MusicalTick,
    pub earlier_frame: PlanPosition,
    pub later_tick: MusicalTick,
    pub later_frame: PlanPosition,
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum IntervalProjectionError {
    #[error(transparent)]
    Storage(#[from] TempoStorageError),
    #[error("interval projection requires a supported arithmetic environment: {0}")]
    Environment(#[from] perty_script::PortableNoteEvaluationError),
    #[error("projection needs {required:?} inputs, capacity is {capacity:?}")]
    Inputs {
        required: ProjectionInputCount,
        capacity: ProjectionInputCount,
    },
    #[error("interval projection exceeds work capacity {capacity:?}")]
    Work { capacity: ProjectionWork },
    #[error("input {input:?} tempo conversion failed: {cause}")]
    Tempo {
        input: ProjectionInputIndex,
        #[source]
        cause: TempoError,
    },
    #[error("input {input:?} reverses observed musical/frame order: {inversion:?}")]
    Order {
        input: ProjectionInputIndex,
        inversion: ProjectionOrderInversion,
    },
}

/// Project all source intervals together. The supplied map is retained, not
/// rebuilt. Its construction environment remains the map constructor's caller's
/// responsibility; this check covers the current thread before querying it.
/// Input and output allocation is off-thread and bounded by the input capacity.
pub fn project_intervals<T>(
    tempo: TempoMap,
    inputs: Vec<IntervalProjectionInput<T>>,
    limits: ProjectionLimits,
) -> Result<PreparedIntervalProjection<T>, IntervalProjectionError> {
    perty_script::validate_portable_note_environment()?;
    if inputs.len() > limits.inputs.get() {
        return Err(IntervalProjectionError::Inputs {
            required: ProjectionInputCount::new(inputs.len()),
            capacity: limits.inputs,
        });
    }
    let positive = inputs
        .iter()
        .filter(|input| matches!(input, IntervalProjectionInput::Interval { .. }))
        .count();
    let work = positive
        .checked_mul(2)
        .and_then(|n| n.checked_add(inputs.len()))
        .and_then(|n| n.checked_add(tempo.segment_count()))
        .filter(|n| *n <= limits.work.get())
        .map(ProjectionWork::new)
        .ok_or(IntervalProjectionError::Work {
            capacity: limits.work,
        })?;
    let quote = IntervalProjectionStorageQuote::for_shape::<T>(
        ProjectionInputCount::new(inputs.len()),
        ProjectionInputCount::new(positive),
    )?;
    let mut points = OrderedPoints::prepare(quote.point_slots())?;
    let mut dispositions = storage::reserve(inputs.len(), "projection dispositions")?;
    for (index, input) in inputs.into_iter().enumerate() {
        let disposition = match input {
            IntervalProjectionInput::Omitted(payload) => {
                IntervalProjectionDisposition::Omitted(payload)
            }
            IntervalProjectionInput::Interval { interval, payload } => {
                let input = ProjectionInputIndex::new(index);
                let start = points.query(&tempo, interval.start(), input)?;
                let end = points.query(&tempo, interval.end(), input)?;
                if start == end {
                    IntervalProjectionDisposition::Collapsed(CollapsedInterval {
                        interval,
                        position: start,
                        payload,
                    })
                } else {
                    // OrderedPoints has checked start < end even against other
                    // intervals' nonadjacent, already observed endpoints.
                    IntervalProjectionDisposition::Interval(ProjectedInterval {
                        interval,
                        start,
                        end,
                        payload,
                    })
                }
            }
        };
        storage::push(&mut dispositions, disposition, "projection dispositions")?;
    }
    Ok(PreparedIntervalProjection {
        tempo,
        dispositions,
        work,
    })
}

struct OrderedPoints(Vec<(MusicalTick, PlanPosition)>);
#[derive(Debug, thiserror::Error)]
enum PointError {
    #[error("{0:?}")]
    Order(ProjectionOrderInversion),
    #[error(transparent)]
    Storage(#[from] TempoStorageError),
}
impl OrderedPoints {
    fn prepare(count: ProjectionPointCount) -> Result<Self, TempoStorageError> {
        Ok(Self(storage::reserve(count.get(), "projection points")?))
    }
    fn get(&self, tick: MusicalTick) -> Option<PlanPosition> {
        self.0
            .binary_search_by_key(&tick, |(tick, _)| *tick)
            .ok()
            .and_then(|index| self.0.get(index))
            .map(|(_, frame)| *frame)
    }
    fn query(
        &mut self,
        tempo: &TempoMap,
        tick: MusicalTick,
        input: ProjectionInputIndex,
    ) -> Result<PlanPosition, IntervalProjectionError> {
        if let Some(position) = self.get(tick) {
            return Ok(position);
        }
        let position = tempo
            .position_of(tick)
            .map_err(|cause| IntervalProjectionError::Tempo { input, cause })?;
        self.record(tick, position).map_err(|error| match error {
            PointError::Order(inversion) => IntervalProjectionError::Order { input, inversion },
            PointError::Storage(error) => IntervalProjectionError::Storage(error),
        })?;
        Ok(position)
    }
    fn record(&mut self, tick: MusicalTick, frame: PlanPosition) -> Result<(), PointError> {
        let found = self.0.binary_search_by_key(&tick, |(tick, _)| *tick);
        let index = match found {
            Ok(index) | Err(index) => index,
        };
        if let Some(&(earlier_tick, earlier_frame)) =
            index.checked_sub(1).and_then(|i| self.0.get(i))
            && earlier_frame > frame
        {
            return Err(PointError::Order(ProjectionOrderInversion {
                earlier_tick,
                earlier_frame,
                later_tick: tick,
                later_frame: frame,
            }));
        }
        if let Some(&(later_tick, later_frame)) = self.0.get(index)
            && frame > later_frame
        {
            return Err(PointError::Order(ProjectionOrderInversion {
                earlier_tick: tick,
                earlier_frame: frame,
                later_tick,
                later_frame,
            }));
        }
        if found.is_ok() {
            let value = self
                .0
                .get_mut(index)
                .ok_or(TempoStorageError::Capacity("projection point index"))?;
            *value = (tick, frame);
        } else {
            storage::insert(&mut self.0, index, (tick, frame), "projection points")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod original;
#[cfg(test)]
mod storage_tests;
