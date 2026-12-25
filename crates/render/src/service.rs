//! Canonical windowless V2 service facade and in-process single-client local delivery
//! state machine (`ADR-0109`, `plans/v2/specs/spec-mcp-delivery.md`, `MCP-INV-001..004`).
//!
//! Composes [`perty_project::authoring::application::ApplicationService`],
//! [`crate::owned_patch`], [`crate::analysis`], and [`crate::viz`] with zero GUI
//! dependencies and no broadcast hub. Transport framing, inherited stdio pipe I/O, and
//! JSON wire parsing remain the responsibility of the outer host transport adapter.
mod error;
mod identity;
mod limits;
pub(crate) use error::bounded_error_text;
pub use error::{ServiceError, bound_diagnostic_text};
pub(crate) use identity::HostId;
pub use identity::{DocumentHandle, RequestId, SessionHandle};
pub use limits::{
    MonotonicInstant, PageSize, RenderFrameLimit, ReplyByteBudget, RequestByteBudget,
    ServiceJobLimits, SlotCapacity, StallTimeout,
};

pub mod grants;
pub mod host;
pub mod operations;

pub use grants::{EffectGrants, RouteGrants, ServiceGrants};
pub use host::{
    CancelOutcome, DEFAULT_STALL_EXPIRY_MS, DeliveredReply, HeadlessCustodyMode,
    HostDeliveryLimits, LocalServiceHost, ReconciliationSnapshot, ServiceCounters, SubmitOutcome,
};
pub use operations::{
    EditReceipt, EntityCount, IdPage, JobCancellationReceipt, JobDiagnosticSummary, JobKindSummary,
    JobListReport, JobPublicationSummary, JobResultPayload, JobResultReport, JobStatusSummary,
    JobSubmissionReceipt, JobTemporarySummary, MAX_BATCH_OPERATIONS, MAX_SYMBOLIC_NOTES,
    PageCursor, PatternAnalysisReport, PatternAudioMeasurement, PatternSvgArtifact, PatternVizView,
    ProjectOverview, ServiceRequest, ServiceResponse,
};

use perty_project::authoring::{
    jobs::{JobBytes, JobCount, JobLimits, WorkCount},
    revision::{ExpectedRevision, OpenInstanceId, ProjectRevision},
};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

/// Maximum bounded FIFO slots per local host (`MCP-INV-003`).
pub const MAX_FIFO_SLOTS: usize = 32;
/// Maximum page size for bounded discovery (`MCP-INV-003`).
pub const MAX_PAGE_SIZE: usize = 32;
/// Hard request staging/slot byte ceiling (64 KiB, `MCP-INV-003`).
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;
/// Hard reply custody byte ceiling (16 KiB, `MCP-INV-003`).
pub const MAX_REPLY_BYTES: usize = 16 * 1024;
/// Maximum fixed stalled-writer expiry duration (5 seconds, `MCP-INV-003`).
pub const MAX_STALL_EXPIRY_MS: u64 = 5_000;
/// Maximum offline frames rendered in a single headless audio analysis or SVG request
/// (10 seconds at 48 kHz) so one request cannot exhaust process memory.
pub const MAX_HEADLESS_RENDER_FRAMES: usize = 480_000;
/// Maximum retained async job records in a local service host so [`ServiceRequest::ListJobs`]
/// always fits within the 16 KiB reply custody ceiling (`MCP-INV-003`, `JOB-INV-019`).
pub const MAX_SERVICE_JOB_RECORDS: usize = 16;
/// Maximum concurrent background worker threads in a local service host (`JOB-INV-019`).
pub const MAX_SERVICE_JOB_WORKERS: usize = 4;
/// Maximum retained capture byte ceiling configurable on [`ServiceJobLimits`] (512 MiB).
pub const MAX_SERVICE_JOB_CAPTURED_BYTES: usize = 512 << 20;
/// Maximum retained result byte ceiling configurable on [`ServiceJobLimits`] (256 MiB).
pub const MAX_SERVICE_JOB_RESULT_BYTES: usize = 256 << 20;
/// Maximum diagnostics returned per [`JobResultReport`] so terminal replies stay bounded.
pub const MAX_SERVICE_JOB_DIAGNOSTICS: usize = 8;
/// Maximum deduplicated compiler qualifications included inline in an arrangement job result
/// so large multi-pass arrangements always fit inside the 16 KiB reply budget (`JOB-INV-012`,
/// `MCP-INV-003`). Exact totals remain reported via `total_qualifications` and
/// `qualifications_truncated`.
pub const MAX_SERVICE_JOB_QUALIFICATIONS: usize = 64;
/// Explicit truncation marker appended whenever bounded diagnostic text is shortened (`JOB-INV-019`).
pub const TRUNCATED_TEXT_SUFFIX: &str = " [truncated]";
/// Hard byte cap on bounded diagnostic error summaries carried in replies.
pub const MAX_ERROR_MESSAGE_BYTES: usize = 256;
/// Minimum reply byte ceiling guaranteed large enough to represent any bounded error outcome.
pub const MIN_REPLY_BYTES: usize = size_of::<ServiceError>() + MAX_ERROR_MESSAGE_BYTES;
