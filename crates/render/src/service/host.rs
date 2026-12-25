//! In-process single-client local delivery host enforcing `ADR-0109` and `MCP-INV-001..004`.
//!
//! Owns the sole [`ApplicationService`] document owner, enforces one opt-in local session
//! lifetime per host instance, refuses any second attachment without disturbing the incumbent,
//! bounds queued requests and unsent replies inside at most 32 shared FIFO slots plus one
//! unadmitted staging slot, enforces strict FIFO owner ordering (including denials and
//! cancellations), retains reply slot custody until explicit OS write acknowledgement
//! (`peek_next_reply` -> `ack_reply_delivered`), enforces a fixed 5-second stalled-output
//! expiry that never resets on partial progress, and preserves the owner's live document and
//! history across disconnects.
mod dispatch;
mod reply;
mod report;
mod session;
use dispatch::{QueuedRequest, QueuedState};
pub use report::{
    CancelOutcome, DeliveredReply, HeadlessCustodyMode, HostDeliveryLimits, ReconciliationSnapshot,
    ServiceCounters, SubmitOutcome,
};
use session::SessionState;

use super::{
    DocumentHandle, HostId, MAX_STALL_EXPIRY_MS, MonotonicInstant, ReplyByteBudget,
    RequestByteBudget, RequestId, ServiceError, ServiceJobLimits, SessionHandle, SlotCapacity,
    StallTimeout, bounded_error_text,
    grants::ServiceGrants,
    operations::{ServiceRequest, ServiceResponse, execute_on_owner},
};
use crate::owned_patch::jobs::NativeJobs;
use perty_project::authoring::{
    application::ApplicationService,
    jobs::{CloseResult, JobError, JobRegistryInstanceId},
    revision::ProjectRevision,
};
use std::collections::VecDeque;
use std::sync::Mutex;

/// Process-wide registry identity ledger ensuring distinct 128-bit [`JobRegistryInstanceId`]
/// tokens across every [`NativeJobs`] instance minted in this process (`JOB-INV-001`).
static MINTED_JOB_REGISTRIES: Mutex<Vec<JobRegistryInstanceId>> = Mutex::new(Vec::new());

/// Default fixed stalled-writer expiry (`MCP-INV-003`: 5 seconds from the first incomplete
/// write, never reset by partial trickle progress).
pub const DEFAULT_STALL_EXPIRY_MS: u64 = MAX_STALL_EXPIRY_MS;

/// Windowless single-client local delivery host over the sole [`ApplicationService`] owner.
///
/// Constructs no window, no UI mailbox, no network listener, and no broadcast hub
/// (`ADR-0109`, `MCP-INV-001`).
#[must_use]
pub struct LocalServiceHost<P> {
    host_id: HostId,
    owner: ApplicationService<P>,
    jobs: Option<NativeJobs>,
    limits: HostDeliveryLimits,
    state: SessionState,
    counters: ServiceCounters,
    uncertain_commits: u64,
}

impl<P> LocalServiceHost<P> {
    /// Create a new headless local delivery host owning `owner` and, when explicitly enabled
    /// via `limits.job_limits`, its bounded [`NativeJobs`] registry (`JOB-INV-001`,
    /// `MCP-INV-003`). Fails closed if the process-wide host identity counter is exhausted
    /// (`MCP-INV-001`) or job registry initialization fails.
    pub fn try_new(
        owner: ApplicationService<P>,
        limits: HostDeliveryLimits,
    ) -> Result<Self, ServiceError> {
        let jobs = match limits.job_limits {
            None => None,
            Some(job_limits) => {
                let mut minted = MINTED_JOB_REGISTRIES.lock().map_err(|_| {
                    ServiceError::Execution(bounded_error_text(
                        "process job registry ledger lock poisoned",
                    ))
                })?;
                let registry = NativeJobs::new(job_limits.into_job_limits(), &minted)
                    .map_err(|err| ServiceError::Execution(bounded_error_text(err.to_string())))?;
                minted.push(registry.instance_id());
                Some(registry)
            }
        };
        Ok(Self {
            host_id: HostId::try_mint()?,
            owner,
            jobs,
            limits,
            state: SessionState::NeverAttached,
            counters: ServiceCounters::default(),
            uncertain_commits: 0,
        })
    }

    /// Borrow the sole document owner directly (local/GUI operator read access).
    pub fn owner(&self) -> &ApplicationService<P> {
        &self.owner
    }

    /// Mutably borrow the sole document owner directly (e.g., concurrent local/GUI edits
    /// while a client is attached or its outbound writer is stalled — `MCP-INV-001`).
    pub fn owner_mut(&mut self) -> &mut ApplicationService<P> {
        &mut self.owner
    }

    /// Borrow the host-owned [`NativeJobs`] registry, if background jobs are enabled on this host.
    pub fn jobs(&self) -> Option<&NativeJobs> {
        self.jobs.as_ref()
    }

    /// Mutably borrow the host-owned [`NativeJobs`] registry so the local operator can poll,
    /// resolve, or forget retained job custody independently of any client session
    /// (`JOB-INV-015`, `JOB-INV-016`, `JOB-INV-018`).
    pub fn jobs_mut(&mut self) -> Option<&mut NativeJobs> {
        self.jobs.as_mut()
    }

    /// Borrow the document owner read-only alongside a mutable handle to the host-owned
    /// [`NativeJobs`] registry (when enabled) so operator callers can admit jobs directly.
    pub fn owner_and_jobs_mut(&mut self) -> (&ApplicationService<P>, Option<&mut NativeJobs>) {
        (&self.owner, self.jobs.as_mut())
    }

    /// Nonblockingly poll finished background workers and (unless closing) dispatch queued
    /// work up to the admitted worker limit (`JOB-INV-018`). No-op when jobs are disabled.
    pub fn poll_jobs(&mut self) -> Result<(), JobError> {
        let Some(jobs) = self.jobs.as_mut() else {
            return Ok(());
        };
        if jobs.is_closing() {
            jobs.poll()
        } else {
            jobs.dispatch()
        }
    }

    /// Nonblocking host job shutdown: stops new job admission/dispatch, requests cooperative
    /// cancellation before publication, joins only observed-finished workers, and returns
    /// [`CloseResult::NotReady`] while any worker, record, or custody remains (`JOB-INV-018`).
    pub fn close_jobs(&mut self) -> Result<CloseResult, JobError> {
        let Some(jobs) = self.jobs.as_mut() else {
            return Ok(CloseResult::Ready);
        };
        jobs.close()
    }

    pub const fn limits(&self) -> HostDeliveryLimits {
        self.limits
    }

    pub const fn counters(&self) -> ServiceCounters {
        self.counters
    }

    /// Current live document revision and uncertain-commit accounting for operator
    /// reconciliation (`MCP-INV-004`). Never automatically retries or mutates the document.
    pub fn reconcile_live_state(&self) -> ReconciliationSnapshot {
        let revision = self.owner.read().snapshot().revision();
        ReconciliationSnapshot {
            document: DocumentHandle::from_revision(revision),
            revision,
            counters: self.counters,
            uncertain_commits: self.uncertain_commits,
            retained_jobs: self.jobs.as_ref().map_or(0, NativeJobs::retained_count),
        }
    }

    /// Number of currently occupied FIFO slots (admitted queued requests + unacknowledged replies).
    pub fn occupied_slots(&self) -> usize {
        match &self.state {
            SessionState::Attached(session) => session.queue.len() + session.replies.len(),
            SessionState::NeverAttached | SessionState::Disconnected => 0,
        }
    }

    /// Whether an unadmitted frame currently rests in the single staging buffer (`MCP-INV-003`).
    pub fn has_staged_request(&self) -> bool {
        matches!(&self.state, SessionState::Attached(s) if s.staging.is_some())
    }

    /// Whether a client session is currently attached.
    pub fn is_attached(&self) -> bool {
        matches!(self.state, SessionState::Attached(_))
    }
}
