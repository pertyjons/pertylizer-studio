//! Host limits, counters and outcomes.
use super::*;

/// Custody policy for headless mutations (`MCP-INV-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeadlessCustodyMode {
    /// Default headless policy: read-only operations on preexisting sources only.
    #[default]
    ReadOnly,
    /// Explicitly enabled mutable custody strictly for local conformance tests or a
    /// separately qualified local operator custody path (`MCP-INV-002`).
    QualifiedMutable,
}

/// Configuration limits for [`LocalServiceHost`] (`MCP-INV-003`).
/// Every ceiling is capped at the normative `MCP-INV-003` bound (`<= 32` slots, `<= 64 KiB`
/// request, `<= 16 KiB` reply, `<= 5 s` stall expiry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct HostDeliveryLimits {
    pub slots: SlotCapacity,
    pub max_request_bytes: RequestByteBudget,
    pub max_reply_bytes: ReplyByteBudget,
    pub stall_timeout: StallTimeout,
    pub custody: HeadlessCustodyMode,
    /// Optional qualified background job registry limits (`MCP-INV-003`: disabled by default —
    /// zero slots, zero bytes, and no worker until explicitly opted in).
    pub job_limits: Option<ServiceJobLimits>,
}

impl Default for HostDeliveryLimits {
    fn default() -> Self {
        Self {
            slots: SlotCapacity::DEFAULT,
            max_request_bytes: RequestByteBudget::DEFAULT,
            max_reply_bytes: ReplyByteBudget::DEFAULT,
            stall_timeout: StallTimeout::DEFAULT,
            custody: HeadlessCustodyMode::ReadOnly,
            job_limits: None,
        }
    }
}

/// Separate bounded diagnostic counters (`MCP-INV-004`). Never logs private payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub struct ServiceCounters {
    pub admitted: u64,
    pub refused: u64,
    pub denied: u64,
    pub stale: u64,
    pub cancelled: u64,
    pub committed: u64,
    pub undelivered_outcomes: u64,
    pub abandoned_staging: u64,
}

/// Operator reconciliation snapshot after disconnect or uncertain reply (`MCP-INV-004`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct ReconciliationSnapshot {
    pub document: DocumentHandle,
    pub revision: ProjectRevision,
    pub counters: ServiceCounters,
    pub uncertain_commits: u64,
    pub retained_jobs: usize,
}

/// One admitted reply waiting in bounded outbound custody (`MCP-INV-003`).
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct DeliveredReply {
    pub request_id: RequestId,
    pub outcome: Result<ServiceResponse, ServiceError>,
    pub committed: bool,
}

/// Result of submitting a request to [`LocalServiceHost`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum SubmitOutcome {
    /// Admitted directly into the bounded FIFO.
    Admitted { request_id: RequestId },
    /// Held unadmitted in the single staging buffer because slots were full or output stalled;
    /// resumes automatically before further reads once capacity and output clear.
    Staged { request_id: RequestId },
}

/// Result of requesting cancellation of a queued request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum CancelOutcome {
    /// Cancellation recorded on the queued item; confirmed when owner dispatch reaches it.
    CancelRequested,
    /// Request already executed/committed or does not match an admitted pending item.
    AlreadyCompletedOrUnknown,
}
