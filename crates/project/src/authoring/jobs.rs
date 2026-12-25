//! Cold application-owned jobs. One host owns one registry across its adapters.
//!
//! Host material implementations describe logical retained bytes, not allocator
//! RSS. Hosts supply closed immutable legacy/options/result families and actual
//! sink observations; this module does not import a V1 engine, frontend or sink.
//! Normal close is nonblocking and retains NotReady custody. Drop is a misuse
//! backstop: it cancels and joins off audio rather than detaching a live worker;
//! hosts must retain a NotReady registry instead of dropping it on their UI.
use super::{
    application::ApplicationService,
    revision::{ExpectedRevision, ProjectRevision, ProjectSnapshot},
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::JoinHandle,
};
use thiserror::Error;

mod worker;
pub use worker::WorkerContext;

mod admission;
mod custody;
use custody::*;
mod execution;
use execution::*;
mod identity;
pub use identity::*;
mod observation;
pub use observation::*;
/// Function pointer prevents uncharged captures hidden in queued closures.
pub type JobWorker<L, O, R> = fn(WorkerContext<L, O, R>) -> Result<R, JobError>;
type Task<L, O, R> = JobWorker<L, O, R>;
struct Record<L, O, R> {
    observation: JobObservation,
    capture: Arc<JobCapture<L>>,
    options: Arc<O>,
    result: Option<Arc<R>>,
    capture_bytes: JobBytes,
    result_bytes: JobBytes,
    payload_limit: JobBytes,
    items: WorkCount,
    frames: WorkCount,
    outputs: Vec<PathBuf>,
    directories: Vec<PathBuf>,
    artifact_limit: JobCount,
    path_limit: JobBytes,
    prepared: bool,
    pending_terminal: Option<JobState>,
    resolution: ResolutionOrdinal,
}
struct Entry<L, O, R> {
    record: Arc<Mutex<Record<L, O, R>>>,
    task: Option<Task<L, O, R>>,
    worker: Option<JoinHandle<()>>,
}
#[must_use]
pub struct JobRegistry<L: JobMaterial, O: JobMaterial, R: JobMaterial> {
    identity: JobRegistryInstanceId,
    next: Option<JobOrdinal>,
    limits: JobLimits,
    closing: bool,
    captured: JobBytes,
    results: JobBytes,
    entries: BTreeMap<JobId, Entry<L, O, R>>,
}
impl<L: JobMaterial, O: JobMaterial, R: JobMaterial> JobRegistry<L, O, R> {
    /// The serialized host owns the single registry. `excluded` includes retained
    /// registry identities; construction never creates a worker.
    pub fn new(limits: JobLimits, excluded: &[JobRegistryInstanceId]) -> Result<Self, JobError> {
        Self::new_with(limits, excluded, getrandom::fill)
    }
    /// Trusted entropy injection for deterministic host controls.
    pub fn new_with(
        limits: JobLimits,
        excluded: &[JobRegistryInstanceId],
        mut fill: impl FnMut(&mut [u8]) -> Result<(), getrandom::Error>,
    ) -> Result<Self, JobError> {
        if limits.records.get() == 0 || limits.workers.get() == 0 {
            return Err(JobError::Limit("zero records/workers"));
        }
        for _ in 0..8 {
            let mut identity = [0; 16];
            fill(&mut identity).map_err(|e| JobError::Preparation(e.to_string()))?;
            let identity = JobRegistryInstanceId(identity);
            if !excluded.contains(&identity) {
                return Ok(Self {
                    identity,
                    next: None,
                    limits,
                    closing: false,
                    captured: JobBytes::new(0),
                    results: JobBytes::new(0),
                    entries: BTreeMap::new(),
                });
            }
        }
        Err(JobError::Limit("registry identity attempts"))
    }
    pub const fn instance_id(&self) -> JobRegistryInstanceId {
        self.identity
    }
    /// Whether normal shutdown (`close`) has been initiated on this registry.
    pub const fn is_closing(&self) -> bool {
        self.closing
    }
    /// Number of retained job records currently owned by this registry (non-blocking,
    /// independent of per-record locks).
    pub fn retained_count(&self) -> usize {
        self.entries.len()
    }
    fn entry(&self, id: JobId) -> Result<&Entry<L, O, R>, JobError> {
        if id.registry != self.identity
            || id.ordinal.as_u64() == 0
            || self.next.is_none_or(|last| id.ordinal > last)
        {
            return Err(JobError::Foreign);
        }
        self.entries.get(&id).ok_or(JobError::AlreadyReleased)
    }
    pub fn captured(&self, id: JobId) -> Result<CapturedJob<L, O>, JobError> {
        let r = self
            .entry(id)?
            .record
            .lock()
            .map_err(|_| JobError::Poisoned)?;
        Ok(CapturedJob {
            input: Arc::clone(&r.capture),
            options: Arc::clone(&r.options),
        })
    }
    pub fn outputs(&self, id: JobId) -> Result<Vec<PathBuf>, JobError> {
        Ok(self
            .entry(id)?
            .record
            .lock()
            .map_err(|_| JobError::Poisoned)?
            .outputs
            .clone())
    }
    pub fn status(&self, id: JobId) -> Result<JobObservation, JobError> {
        Ok(self
            .entry(id)?
            .record
            .lock()
            .map_err(|_| JobError::Poisoned)?
            .observation
            .clone())
    }
    pub fn list(&self) -> Result<Vec<JobObservation>, JobError> {
        self.entries.keys().map(|id| self.status(*id)).collect()
    }
    pub fn result(&self, id: JobId) -> Result<RetainedResult<R>, JobError> {
        let record = self
            .entry(id)?
            .record
            .lock()
            .map_err(|_| JobError::Poisoned)?;
        if !record.observation.state.is_terminal() {
            return Err(JobError::NotReady);
        }
        Ok(RetainedResult {
            observation: record.observation.clone(),
            payload: record.result.clone(),
        })
    }
    pub fn close(&mut self) -> Result<CloseResult, JobError> {
        self.closing = true;
        let ids: Vec<_> = self.entries.keys().copied().collect();
        for id in ids {
            self.cancel(id)?;
        }
        self.poll()?;
        if self.entries.is_empty() {
            Ok(CloseResult::Ready)
        } else {
            Ok(CloseResult::NotReady(self.list()?))
        }
    }
}
impl<L: JobMaterial, O: JobMaterial, R: JobMaterial> Drop for JobRegistry<L, O, R> {
    fn drop(&mut self) {
        // Fail closed on host misuse: dropping a NotReady owner must not detach
        // its worker. Normal host shutdown must use close/poll/resolve/forget.
        for entry in self.entries.values_mut() {
            if let Ok(mut r) = entry.record.lock() {
                r.observation.cancel_requested = true;
            }
            if let Some(handle) = entry.worker.take()
                && handle.join().is_err()
            {
                eprintln!("project job supervisor failed during owner drop");
            }
        }
    }
}

#[cfg(test)]
mod tests;
