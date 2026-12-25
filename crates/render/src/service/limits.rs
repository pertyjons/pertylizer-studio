//! Validated sizes, budgets and timeouts.
use super::*;

/// Validated discovery page size in `1..=MAX_PAGE_SIZE` (`MCP-INV-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct PageSize(usize);

impl PageSize {
    pub const DEFAULT: Self = Self(MAX_PAGE_SIZE);

    pub fn new(size: usize) -> Result<Self, ServiceError> {
        if size == 0 || size > MAX_PAGE_SIZE {
            return Err(ServiceError::InvalidRequest("page size must be 1..=32"));
        }
        Ok(Self(size))
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

/// Validated FIFO reservation slot count in `1..=MAX_FIFO_SLOTS` (`MCP-INV-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct SlotCapacity(usize);

impl SlotCapacity {
    pub const DEFAULT: Self = Self(MAX_FIFO_SLOTS);

    pub fn new(slots: usize) -> Result<Self, ServiceError> {
        if slots == 0 || slots > MAX_FIFO_SLOTS {
            return Err(ServiceError::InvalidRequest("slot capacity must be 1..=32"));
        }
        Ok(Self(slots))
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

/// Validated request byte ceiling in `1..=MAX_REQUEST_BYTES` (`MCP-INV-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct RequestByteBudget(usize);

impl RequestByteBudget {
    pub const DEFAULT: Self = Self(MAX_REQUEST_BYTES);

    pub fn new(bytes: usize) -> Result<Self, ServiceError> {
        if bytes == 0 || bytes > MAX_REQUEST_BYTES {
            return Err(ServiceError::InvalidRequest(
                "request byte budget must be 1..=65536",
            ));
        }
        Ok(Self(bytes))
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

/// Validated reply byte ceiling in `1..=MAX_REPLY_BYTES` (`MCP-INV-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct ReplyByteBudget(usize);

impl ReplyByteBudget {
    pub const DEFAULT: Self = Self(MAX_REPLY_BYTES);

    pub fn new(bytes: usize) -> Result<Self, ServiceError> {
        if !(MIN_REPLY_BYTES..=MAX_REPLY_BYTES).contains(&bytes) {
            return Err(ServiceError::InvalidRequest(
                "reply byte budget must be within MIN_REPLY_BYTES..=16384",
            ));
        }
        Ok(Self(bytes))
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

/// Monotonic millisecond clock instant supplied by the host runtime (`MCP-INV-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[must_use]
pub struct MonotonicInstant(u64);

impl MonotonicInstant {
    pub const fn from_millis(ms: u64) -> Self {
        Self(ms)
    }

    pub const fn as_millis(self) -> u64 {
        self.0
    }

    pub const fn saturating_elapsed_ms(self, earlier: Self) -> u64 {
        self.0.saturating_sub(earlier.0)
    }
}

/// Validated fixed stalled-writer timeout duration in `1..=MAX_STALL_EXPIRY_MS` (`MCP-INV-003`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct StallTimeout(u64);

impl StallTimeout {
    pub const DEFAULT: Self = Self(MAX_STALL_EXPIRY_MS);

    pub fn from_millis(ms: u64) -> Result<Self, ServiceError> {
        if ms == 0 || ms > MAX_STALL_EXPIRY_MS {
            return Err(ServiceError::InvalidRequest(
                "stall timeout must be 1..=5000 ms",
            ));
        }
        Ok(Self(ms))
    }

    pub const fn as_millis(self) -> u64 {
        self.0
    }
}

/// Bounded offline frame limit for headless pattern audio analysis and SVG visualization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct RenderFrameLimit(usize);

impl RenderFrameLimit {
    pub fn new(frames: usize) -> Result<Self, ServiceError> {
        if frames == 0 || frames > MAX_HEADLESS_RENDER_FRAMES {
            return Err(ServiceError::InvalidRequest(
                "render frame limit must be 1..=480_000",
            ));
        }
        Ok(Self(frames))
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

/// Validated bounded resource limits for a qualified host's single
/// [`crate::owned_patch::jobs::NativeJobs`] registry (`JOB-INV-001`, `JOB-INV-019`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ServiceJobLimits {
    pub(super) records: JobCount,
    pub(super) queued: JobCount,
    pub(super) workers: JobCount,
    pub(super) captured_bytes: JobBytes,
    pub(super) result_bytes: JobBytes,
    pub(super) frames_per_job: WorkCount,
}

impl ServiceJobLimits {
    pub const DEFAULT: Self = Self {
        records: JobCount::new(8),
        queued: JobCount::new(8),
        workers: JobCount::new(2),
        captured_bytes: JobBytes::new(128 << 20),
        result_bytes: JobBytes::new(128 << 20),
        frames_per_job: WorkCount::new(24_000_000),
    };

    /// Construct validated service job limits within the normative host ceilings.
    pub fn new(
        records: JobCount,
        queued: JobCount,
        workers: JobCount,
    ) -> Result<Self, ServiceError> {
        if records.get() == 0 || records.get() > MAX_SERVICE_JOB_RECORDS {
            return Err(ServiceError::InvalidRequest(
                "service job record limit must be 1..=16",
            ));
        }
        if queued.get() == 0 || queued.get() > records.get() {
            return Err(ServiceError::InvalidRequest(
                "service job queue limit must be 1..=records",
            ));
        }
        if workers.get() == 0 || workers.get() > MAX_SERVICE_JOB_WORKERS {
            return Err(ServiceError::InvalidRequest(
                "service job worker limit must be 1..=4",
            ));
        }
        Ok(Self {
            records,
            queued,
            workers,
            ..Self::DEFAULT
        })
    }

    pub const fn with_byte_budgets(
        mut self,
        captured_bytes: JobBytes,
        result_bytes: JobBytes,
    ) -> Result<Self, ServiceError> {
        if captured_bytes.get() == 0 || captured_bytes.get() > MAX_SERVICE_JOB_CAPTURED_BYTES {
            return Err(ServiceError::InvalidRequest(
                "job capture byte budget must be 1..=512 MiB",
            ));
        }
        if result_bytes.get() == 0 || result_bytes.get() > MAX_SERVICE_JOB_RESULT_BYTES {
            return Err(ServiceError::InvalidRequest(
                "job result byte budget must be 1..=256 MiB",
            ));
        }
        self.captured_bytes = captured_bytes;
        self.result_bytes = result_bytes;
        Ok(self)
    }

    pub const fn records(self) -> JobCount {
        self.records
    }

    pub const fn queued(self) -> JobCount {
        self.queued
    }

    pub const fn workers(self) -> JobCount {
        self.workers
    }

    pub const fn into_job_limits(self) -> JobLimits {
        JobLimits {
            records: self.records,
            queued: self.queued,
            workers: self.workers,
            captured_bytes: self.captured_bytes,
            result_bytes: self.result_bytes,
            items_per_job: WorkCount::new(4),
            frames_per_job: self.frames_per_job,
            artifacts_per_job: JobCount::new(1),
            path_bytes: JobBytes::new(4096),
        }
    }
}

impl Default for ServiceJobLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}
