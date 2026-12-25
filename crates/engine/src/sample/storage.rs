//! Scalar staging and shared PCM backing; ordinary Arc allocation remains infallible.
use crate::quantities::PreparedBytes;
use std::{alloc::Layout, sync::atomic::AtomicUsize};
use thiserror::Error;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SampleStorageError {
    #[error("prepared sample backing layout overflows")]
    Layout,
    #[error("prepared sample buffer capacity is smaller than its value count")]
    Capacity,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SampleValueCount(usize);
impl SampleValueCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PreparedSampleStorageQuote {
    values: SampleValueCount,
    capacity: SampleValueCount,
    staging: PreparedBytes,
    retained: PreparedBytes,
    construction: PreparedBytes,
}
impl PreparedSampleStorageQuote {
    /// Exact input-buffer capacity. Layout only; does not inspect scalar values.
    pub fn for_values(values: SampleValueCount) -> Result<Self, SampleStorageError> {
        Self::for_buffer(values, values)
    }
    /// Capacity is quoted at construction and is not stored in PreparedSample.
    pub fn for_buffer(
        values: SampleValueCount,
        capacity: SampleValueCount,
    ) -> Result<Self, SampleStorageError> {
        if capacity.get() < values.get() {
            return Err(SampleStorageError::Capacity);
        }
        let staging = Layout::array::<f32>(capacity.get())
            .map_err(|_| SampleStorageError::Layout)?
            .size();
        let payload = Layout::array::<f32>(values.get()).map_err(|_| SampleStorageError::Layout)?;
        // Supported std Arc layout, also used by canonical recording ownership accounting.
        // Independent public-constructor witnesses detect a changed control block layout.
        let retained = Layout::new::<[AtomicUsize; 2]>()
            .extend(payload)
            .map_err(|_| SampleStorageError::Layout)?
            .0
            .pad_to_align()
            .size();
        let construction = staging
            .checked_add(retained)
            .ok_or(SampleStorageError::Layout)?;
        let bytes = |n| {
            u64::try_from(n)
                .map(PreparedBytes::measured)
                .map_err(|_| SampleStorageError::Layout)
        };
        Ok(Self {
            values,
            capacity,
            staging: bytes(staging)?,
            retained: bytes(retained)?,
            construction: bytes(construction)?,
        })
    }
    pub const fn values(self) -> SampleValueCount {
        self.values
    }
    pub const fn input_capacity(self) -> SampleValueCount {
        self.capacity
    }
    pub const fn staging_backing_bound(self) -> PreparedBytes {
        self.staging
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    /// Staging plus new Arc while both coexist; not allocator metadata or OOM recovery.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
}
