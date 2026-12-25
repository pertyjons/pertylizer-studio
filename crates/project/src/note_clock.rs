//! Prepared fractional musical clock for physical-rate note preparation.
//! Final renderer-frame conversion remains Sound Core's authority.

use crate::{
    document::ProjectDocument,
    transport::{TempoBpm, TempoShape},
};
mod storage;
pub use storage::{
    NoteClockObservationCount, NoteClockObservationStorageQuote, NoteClockStorageBytes,
    NoteClockStorageQuote,
};
use storage::{ObservedPoint, TempoPoint, push, reserve};
use thiserror::Error;

/// Off-thread observed-point ordering, including non-adjacent lookahead.
#[must_use]
pub(crate) struct ClockSamples(Vec<ObservedPoint>);
impl ClockSamples {
    pub(crate) fn prepare(quote: NoteClockObservationStorageQuote) -> Result<Self, NoteClockError> {
        let entries = reserve(quote.observations().get(), "clock observations")?;
        #[cfg(test)]
        storage::trace_new(quote.observations().get());
        Ok(Self(entries))
    }
    pub(crate) fn get(&self, point: ProjectClockPoint) -> Option<ProjectClockSeconds> {
        #[cfg(test)]
        storage::trace_get();
        self.0
            .binary_search_by_key(&point, |(point, _)| *point)
            .ok()
            .and_then(|index| self.0.get(index))
            .map(|(_, value)| *value)
    }
    pub(crate) fn record(
        &mut self,
        point: ProjectClockPoint,
        value: ProjectClockSeconds,
    ) -> Result<bool, NoteClockError> {
        match self.0.binary_search_by_key(&point, |(point, _)| *point) {
            Ok(index) => Ok(self
                .0
                .get(index)
                .is_some_and(|(_, previous)| *previous == value)),
            Err(index) => {
                if index
                    .checked_sub(1)
                    .and_then(|i| self.0.get(i))
                    .is_some_and(|(_, previous)| previous.as_f64() >= value.as_f64())
                    || self
                        .0
                        .get(index)
                        .is_some_and(|(_, next)| next.as_f64() <= value.as_f64())
                {
                    return Ok(false);
                }
                if self.0.len() == self.0.capacity() {
                    return Err(NoteClockError::StorageCapacity("clock observations"));
                }
                self.0.insert(index, (point, value));
                #[cfg(test)]
                storage::trace_insert(self.0.len());
                Ok(true)
            }
        }
    }
    #[cfg(test)]
    fn backing_bytes(&self) -> Result<NoteClockStorageBytes, NoteClockError> {
        storage::bytes::<ObservedPoint>(self.0.capacity())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct SignedSongTick(i128);
impl SignedSongTick {
    pub const fn new(value: i128) -> Self {
        Self(value)
    }
    pub const fn as_i128(self) -> i128 {
        self.0
    }
}
impl From<crate::automation::SongTick> for SignedSongTick {
    fn from(value: crate::automation::SongTick) -> Self {
        Self(i128::from(value.as_u64()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockPointOffset {
    AtTick,
    BeforeHalf,
    AfterHalf,
}

/// Exact half-tick coordinates. Doubled values are bounded by +/-2^53.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct ProjectClockPoint(i64);
impl ProjectClockPoint {
    pub fn at_tick(tick: SignedSongTick) -> Result<Self, NoteClockError> {
        Self::build(tick, ClockPointOffset::AtTick)
    }
    pub fn before_half(tick: SignedSongTick) -> Result<Self, NoteClockError> {
        Self::build(tick, ClockPointOffset::BeforeHalf)
    }
    pub fn after_half(tick: SignedSongTick) -> Result<Self, NoteClockError> {
        Self::build(tick, ClockPointOffset::AfterHalf)
    }
    fn build(tick: SignedSongTick, offset: ClockPointOffset) -> Result<Self, NoteClockError> {
        let delta = match offset {
            ClockPointOffset::AtTick => 0,
            ClockPointOffset::BeforeHalf => -1,
            ClockPointOffset::AfterHalf => 1,
        };
        let doubled = tick.0.checked_mul(2).and_then(|v| v.checked_add(delta));
        let value = doubled
            .filter(|v| v.unsigned_abs() <= (1_u128 << 53))
            .and_then(|v| i64::try_from(v).ok())
            .ok_or(NoteClockError::Position { tick, offset })?;
        Ok(Self(value))
    }
    pub fn as_ticks_f64(self) -> f64 {
        signed_f64(self.0) * 0.5
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct ProjectClockSeconds(f64);
impl ProjectClockSeconds {
    pub const fn as_f64(self) -> f64 {
        self.0
    }
    fn checked(value: f64, at: ProjectClockPoint) -> Result<Self, NoteClockError> {
        if !value.is_finite() {
            return Err(NoteClockError::Time { at });
        }
        Ok(Self(value))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct NoteClockSegmentCount(usize);
impl NoteClockSegmentCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum NoteClockError {
    #[error("note clock storage layout overflows")]
    StorageLayout,
    #[error("note clock storage allocation refused for {0}")]
    StorageAllocation(&'static str),
    #[error("note clock storage grant/capacity violated for {0}")]
    StorageCapacity(&'static str),
    #[error("clock point {tick:?} {offset:?} is outside the exact half-tick domain")]
    Position {
        tick: SignedSongTick,
        offset: ClockPointOffset,
    },
    #[error("clock needs {required:?} segments, capacity is {capacity:?}")]
    Capacity {
        required: NoteClockSegmentCount,
        capacity: NoteClockSegmentCount,
    },
    #[error("clock segment count overflows")]
    CountOverflow,
    #[error("clock time at {at:?} is not finite")]
    Time { at: ProjectClockPoint },
    #[error("clock interval end {end:?} precedes {start:?}")]
    Reversed {
        start: ProjectClockPoint,
        end: ProjectClockPoint,
    },
    #[error("distinct clock points {start:?} and {end:?} collapse or reverse in seconds")]
    Collapsed {
        start: ProjectClockPoint,
        end: ProjectClockPoint,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct Segment {
    start: ProjectClockPoint,
    bpm: TempoBpm,
    seconds: ProjectClockSeconds,
    ramp: Option<(ProjectClockPoint, TempoBpm)>,
}
impl Segment {
    fn seconds_from(&self, at: ProjectClockPoint) -> f64 {
        let beats = delta_ticks(self.start, at) / 960.0;
        // Same expression/ordering as Sound Core; do not replace with an
        // independently rounded period * beats or average-period integral.
        let linear = beats * 60.0 / self.bpm.as_f64();
        let Some((end, end_bpm)) = self.ramp else {
            return linear;
        };
        let period = 60.0 / self.bpm.as_f64();
        let end_period = 60.0 / end_bpm.as_f64();
        let full = delta_ticks(self.start, end) / 960.0;
        linear + (end_period - period) * beats * beats / (2.0 * full)
    }
}

/// Immutable, unrounded seconds. It is not a sample clock or admission proof.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedProjectNoteClock {
    baseline: TempoBpm,
    segments: Vec<Segment>,
}
impl PreparedProjectNoteClock {
    pub fn segment_count(&self) -> NoteClockSegmentCount {
        NoteClockSegmentCount::new(self.segments.len())
    }
    pub fn seconds_at(&self, at: ProjectClockPoint) -> Result<ProjectClockSeconds, NoteClockError> {
        if at.0 < 0 {
            return ProjectClockSeconds::checked(
                (at.as_ticks_f64() / 960.0) * 60.0 / self.baseline.as_f64(),
                at,
            );
        }
        let segment = self.segment(at)?;
        ProjectClockSeconds::checked(segment.seconds.0 + segment.seconds_from(at), at)
    }
    pub fn interval_seconds(
        &self,
        start: ProjectClockPoint,
        end: ProjectClockPoint,
    ) -> Result<ProjectClockSeconds, NoteClockError> {
        if end < start {
            return Err(NoteClockError::Reversed { start, end });
        }
        if end == start {
            return Ok(ProjectClockSeconds(0.0));
        }
        let elapsed = self.seconds_at(end)?.0 - self.seconds_at(start)?.0;
        if !elapsed.is_finite() {
            return Err(NoteClockError::Time { at: end });
        }
        if elapsed <= 0.0 {
            return Err(NoteClockError::Collapsed { start, end });
        }
        Ok(ProjectClockSeconds(elapsed))
    }
    pub fn tempo_at(&self, at: ProjectClockPoint) -> Result<TempoBpm, NoteClockError> {
        if at.0 < 0 {
            return Ok(self.baseline);
        }
        let segment = self.segment(at)?;
        let Some((end, end_bpm)) = segment.ramp else {
            return Ok(segment.bpm);
        };
        let beats = delta_ticks(segment.start, at) / 960.0;
        let full = delta_ticks(segment.start, end) / 960.0;
        let fraction = beats / full;
        let period = 60.0 / segment.bpm.as_f64();
        let final_period = 60.0 / end_bpm.as_f64();
        let weighted = period * (1.0 - fraction) + final_period * fraction;
        // The exact interpolated period lies in this interval. This intrinsic
        // roundoff bound is Sound Core's and never repairs authored tempo input.
        let value = 60.0 / weighted.clamp(period.min(final_period), period.max(final_period));
        TempoBpm::try_from(value).map_err(|_| NoteClockError::Time { at })
    }
    fn segment(&self, at: ProjectClockPoint) -> Result<&Segment, NoteClockError> {
        let index = self.segments.partition_point(|segment| segment.start <= at);
        index
            .checked_sub(1)
            .and_then(|i| self.segments.get(i))
            .ok_or(NoteClockError::Time { at })
    }
}

impl ProjectDocument {
    pub fn project_note_clock_storage_quote(
        &self,
        capacity: NoteClockSegmentCount,
    ) -> Result<NoteClockStorageQuote, NoteClockError> {
        NoteClockStorageQuote::for_document(self, capacity)
    }
    pub fn prepare_project_note_clock(
        &self,
        capacity: NoteClockSegmentCount,
    ) -> Result<PreparedProjectNoteClock, NoteClockError> {
        let transport = &self.data().transport;
        let baseline_needed = transport
            .tempo_changes
            .first()
            .is_none_or(|change| change.at.as_u64() != 0);
        let quote = self.project_note_clock_storage_quote(capacity)?;
        let count = quote.segments().get();
        let zero = ProjectClockPoint::at_tick(SignedSongTick::new(0))?;
        let mut points: Vec<TempoPoint> = reserve(count, "clock tempo points")?;
        if baseline_needed {
            push(
                &mut points,
                (zero, transport.default_tempo, TempoShape::Step),
                "clock tempo points",
            )?;
        }
        for change in &transport.tempo_changes {
            push(
                &mut points,
                (
                    ProjectClockPoint::at_tick(change.at.into())?,
                    change.bpm,
                    change.shape,
                ),
                "clock tempo points",
            )?;
        }
        let mut segments: Vec<Segment> = reserve(count, "clock segments")?;
        for (index, &(start, bpm, shape)) in points.iter().enumerate() {
            let seconds = if let Some(previous) = segments.last() {
                ProjectClockSeconds::checked(
                    previous.seconds.0 + previous.seconds_from(start),
                    start,
                )?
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
            push(
                &mut segments,
                Segment {
                    start,
                    bpm,
                    seconds,
                    ramp,
                },
                "clock segments",
            )?;
        }
        Ok(PreparedProjectNoteClock {
            baseline: transport.default_tempo,
            segments,
        })
    }
}

fn delta_ticks(start: ProjectClockPoint, end: ProjectClockPoint) -> f64 {
    signed_f64(end.0 - start.0) * 0.5
}

#[allow(clippy::cast_possible_truncation)] // Masked halves are proven u32 values.
fn signed_f64(value: i64) -> f64 {
    let magnitude = value.unsigned_abs();
    let value_f64 = f64::from((magnitude >> 32) as u32) * 4_294_967_296.0
        + f64::from((magnitude & 0xffff_ffff) as u32);
    if value < 0 { -value_f64 } else { value_f64 }
}

#[cfg(test)]
pub(crate) mod original;
#[cfg(test)]
mod storage_tests;
