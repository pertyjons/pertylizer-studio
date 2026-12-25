//! Additional projection arrays only; the supplied map/input/payload owners are separate.
use super::*;
use crate::quantities::PreparedBytes;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ProjectionPointCount(usize);
impl ProjectionPointCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct IntervalProjectionStorageQuote {
    points: ProjectionPointCount,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl IntervalProjectionStorageQuote {
    /// Worst case before caller input construction. Inherited owners are excluded.
    pub fn for_capacity<T>(inputs: ProjectionInputCount) -> Result<Self, TempoStorageError> {
        Self::for_shape::<T>(inputs, inputs)
    }
    /// Counts additional new array backings without allocation or forward conversion.
    pub fn for_inputs<T>(inputs: &[IntervalProjectionInput<T>]) -> Result<Self, TempoStorageError> {
        let positive = inputs
            .iter()
            .filter(|i| matches!(i, IntervalProjectionInput::Interval { .. }))
            .count();
        Self::for_shape::<T>(
            ProjectionInputCount::new(inputs.len()),
            ProjectionInputCount::new(positive),
        )
    }
    pub fn for_shape<T>(
        inputs: ProjectionInputCount,
        positive: ProjectionInputCount,
    ) -> Result<Self, TempoStorageError> {
        if positive.get() > inputs.get() {
            return Err(TempoStorageError::Capacity("positive projection inputs"));
        }
        let points = positive
            .get()
            .checked_mul(2)
            .ok_or(TempoStorageError::Layout)?;
        let retained = storage::bytes::<IntervalProjectionDisposition<T>>(inputs.get())?;
        Ok(Self {
            points: ProjectionPointCount::new(points),
            construction: storage::add(
                retained,
                storage::bytes::<(MusicalTick, PlanPosition)>(points)?,
            )?,
            retained,
        })
    }
    pub const fn point_slots(self) -> ProjectionPointCount {
        self.points
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}
