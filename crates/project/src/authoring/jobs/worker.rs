use super::*;
use std::{
    fs::{File, OpenOptions},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

/// Only the supervised worker receives this capability. It cannot forget a row,
/// alter a canonical owner, create a registry, or acknowledge its own result.
pub struct WorkerContext<L, O, R> {
    pub(super) record: Arc<Mutex<Record<L, O, R>>>,
}
impl<L, O, R> WorkerContext<L, O, R> {
    /// The exact canonical destinations admitted by the registry. Workers must
    /// use these paths for prepared/publication facts and actual replacement.
    pub fn outputs(&self) -> Result<Vec<PathBuf>, JobError> {
        Ok(self
            .record
            .lock()
            .map_err(|_| JobError::Poisoned)?
            .outputs
            .clone())
    }
    pub fn capture(&self) -> Result<Arc<JobCapture<L>>, JobError> {
        Ok(Arc::clone(
            &self.record.lock().map_err(|_| JobError::Poisoned)?.capture,
        ))
    }
    pub fn options(&self) -> Result<Arc<O>, JobError> {
        Ok(Arc::clone(
            &self.record.lock().map_err(|_| JobError::Poisoned)?.options,
        ))
    }
    pub fn checkpoint(&self) -> Result<(), JobError> {
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        check_cancellation(&mut r)
    }
    pub fn progress(&self, value: JobProgress) -> Result<(), JobError> {
        if value.total.is_some_and(|total| value.completed > total) {
            return Err(JobError::State);
        }
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        check_cancellation(&mut r)?;
        if !matches!(
            r.observation.state,
            JobState::Running | JobState::Publishing
        ) {
            return Err(JobError::State);
        }
        let limit = match value.unit {
            WorkUnit::Frames => r.frames,
            WorkUnit::Items => r.items,
            WorkUnit::Bytes => {
                if value.completed.get() != 0 || value.total.is_some() {
                    return Err(JobError::Limit("byte progress is not admitted"));
                }
                WorkCount::new(0)
            }
        };
        if value.completed > limit || value.total.is_some_and(|total| total > limit) {
            return Err(JobError::Limit("admitted progress work"));
        }
        if r.observation.progress.as_ref().is_some_and(|old| {
            old.stage == value.stage
                && (old.unit != value.unit
                    || old.completed > value.completed
                    || (old.total.is_some() && old.total != value.total))
        }) {
            return Err(JobError::State);
        }
        r.observation.progress = Some(value);
        Ok(())
    }
    /// Register custody before OS creation. Create-new prevents overwriting an
    /// existing user's file; failure still reports the attempted path explicitly.
    pub fn create_temporary(&self, path: PathBuf) -> Result<File, JobError> {
        let parent = path.parent().ok_or(JobError::State)?;
        let parent = std::fs::canonicalize(parent)?;
        let name = path.file_name().ok_or(JobError::State)?;
        let path = parent.join(name);
        {
            let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
            check_cancellation(&mut r)?;
            if r.observation.state != JobState::Running {
                return Err(JobError::State);
            }
            if !r.directories.contains(&parent) || r.outputs.contains(&path) {
                return Err(JobError::State);
            }
            if r.observation.temporaries.len() >= r.artifact_limit.get()
                || path.as_os_str().len() > r.path_limit.get()
            {
                return Err(JobError::Limit("temporary custody"));
            }
            if r.observation.temporaries.iter().any(|t| t.path == path) {
                return Err(JobError::State);
            }
            r.observation.temporaries.push(TemporaryFact {
                path: path.clone(),
                outcome: TemporaryOutcome::CreationUnknown(
                    "creation reserved; outcome unobserved".into(),
                ),
            });
        }
        let result = OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(&path);
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        let fact = r
            .observation
            .temporaries
            .iter_mut()
            .find(|t| t.path == path)
            .ok_or(JobError::State)?;
        match result {
            Ok(file) => {
                fact.outcome = TemporaryOutcome::Owned;
                Ok(file)
            }
            Err(error) => {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    fact.outcome = TemporaryOutcome::NotCreated;
                } else {
                    fact.outcome =
                        TemporaryOutcome::CreationUnknown(bounded_message(&error.to_string()));
                }
                Err(JobError::Io(error))
            }
        }
    }
    /// Trusted sink boundary: call only after *all* outputs are finalized,
    /// synced and hashed. Host payload retains their exact digest/shape/options.
    /// The registry verifies the complete declared output set, not fake IO facts.
    pub fn outputs_prepared(&self, paths: &[PathBuf]) -> Result<(), JobError> {
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        check_cancellation(&mut r)?;
        if r.observation.state != JobState::Running
            || paths.len() != r.outputs.len()
            || paths.iter().any(|p| !r.outputs.contains(p))
        {
            return Err(JobError::State);
        }
        let mut sorted = paths.to_vec();
        sorted.sort();
        sorted.dedup();
        if sorted.len() != paths.len() {
            return Err(JobError::State);
        }
        r.prepared = true;
        r.observation.publications = paths
            .iter()
            .map(|p| PublicationFact {
                path: p.clone(),
                outcome: PublicationOutcome::Prepared,
                prepared_digest: None,
                prepared_bytes: None,
                durability: None,
            })
            .collect();
        Ok(())
    }
    /// The actual finalized sink supplies its hash/length; these are prepared
    /// facts until a separately observed publication names the same output.
    pub fn output_details(
        &self,
        path: &Path,
        digest: OutputDigest,
        bytes: JobBytes,
    ) -> Result<(), JobError> {
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        check_cancellation(&mut r)?;
        if r.observation.state != JobState::Running {
            return Err(JobError::State);
        }
        let fact = r
            .observation
            .publications
            .iter_mut()
            .find(|f| f.path == path)
            .ok_or(JobError::State)?;
        if fact.prepared_digest.is_some() {
            return Err(JobError::State);
        }
        fact.prepared_digest = Some(digest);
        fact.prepared_bytes = Some(bytes);
        Ok(())
    }
    pub fn begin_publication(&self) -> Result<(), JobError> {
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        check_cancellation(&mut r)?;
        if r.observation.state != JobState::Running
            || r.outputs.is_empty()
            || !r.prepared
            || r.observation
                .publications
                .iter()
                .any(|f| f.prepared_digest.is_none() || f.prepared_bytes.is_none())
        {
            return Err(JobError::State);
        }
        r.observation.state = JobState::Publishing;
        Ok(())
    }
    /// Call immediately before the corresponding irreversible OS operation.
    pub fn publication_started(&self, path: &Path) -> Result<(), JobError> {
        self.observe_publication(path, PublicationOutcome::InFlight)
    }
    /// Journal the directory sync before the OS call, after observed replacement.
    pub fn publication_durability_started(&self, path: &Path) -> Result<(), JobError> {
        self.observe_durability(path, PublicationDurability::InFlight)
    }
    /// Supply only the outcome of the actual directory durability operation.
    pub fn publication_durability_observed(
        &self,
        path: &Path,
        outcome: PublicationDurability,
    ) -> Result<(), JobError> {
        if outcome == PublicationDurability::InFlight {
            return Err(JobError::State);
        }
        self.observe_durability(path, outcome)
    }
    fn observe_durability(
        &self,
        path: &Path,
        outcome: PublicationDurability,
    ) -> Result<(), JobError> {
        let mut record = self.record.lock().map_err(|_| JobError::Poisoned)?;
        if record.observation.state != JobState::Publishing {
            return Err(JobError::State);
        }
        let fact = record
            .observation
            .publications
            .iter_mut()
            .find(|fact| fact.path == path)
            .ok_or(JobError::State)?;
        if fact.outcome != PublicationOutcome::Published {
            return Err(JobError::State);
        }
        match (&fact.durability, &outcome) {
            (None, PublicationDurability::InFlight)
            | (
                Some(PublicationDurability::InFlight),
                PublicationDurability::Synced | PublicationDurability::Failed(_),
            ) => {}
            _ => return Err(JobError::State),
        }
        fact.durability = Some(match outcome {
            PublicationDurability::Failed(message) => {
                PublicationDurability::Failed(bounded_message(&message))
            }
            other => other,
        });
        Ok(())
    }
    /// Report only actual sink observations. Publishing includes replacement and
    /// any later durability/companion steps; an error never implies no replacement.
    pub fn publication_observed(
        &self,
        path: &Path,
        outcome: PublicationOutcome,
    ) -> Result<(), JobError> {
        if matches!(
            outcome,
            PublicationOutcome::Prepared | PublicationOutcome::InFlight
        ) {
            return Err(JobError::State);
        }
        let outcome = match outcome {
            PublicationOutcome::Failed(message) => {
                PublicationOutcome::Failed(bounded_message(&message))
            }
            other => other,
        };
        self.observe_publication(path, outcome)
    }
    fn observe_publication(
        &self,
        path: &Path,
        outcome: PublicationOutcome,
    ) -> Result<(), JobError> {
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        if r.observation.state != JobState::Publishing {
            return Err(JobError::State);
        }
        let fact = r
            .observation
            .publications
            .iter_mut()
            .find(|f| f.path == path)
            .ok_or(JobError::State)?;
        if !matches!(
            (&fact.outcome, &outcome),
            (PublicationOutcome::Prepared, PublicationOutcome::InFlight)
                | (
                    PublicationOutcome::InFlight,
                    PublicationOutcome::Published | PublicationOutcome::Failed(_)
                )
        ) {
            return Err(JobError::State);
        }
        fact.outcome = outcome;
        Ok(())
    }
    /// Successful rename consumed this exact owned temporary. A failed later
    /// durability step does not make it a remaining temporary again.
    pub fn temporary_published(&self, path: &Path) -> Result<(), JobError> {
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        if r.observation.state != JobState::Publishing {
            return Err(JobError::State);
        }
        let fact = r
            .observation
            .temporaries
            .iter_mut()
            .find(|t| t.path == path)
            .ok_or(JobError::State)?;
        if fact.outcome != TemporaryOutcome::Owned {
            return Err(JobError::State);
        }
        fact.outcome = TemporaryOutcome::Removed;
        Ok(())
    }
}

pub(super) fn run<L: JobMaterial, O: JobMaterial, R: JobMaterial>(
    context: WorkerContext<L, O, R>,
    task: Task<L, O, R>,
) {
    let record = Arc::clone(&context.record);
    // Host panics, result-material auditing and host destructors are supervised
    // outside the record lock. The owner keeps original capture/custody leases.
    let payload_limit = match record.lock() {
        Ok(r) => r.payload_limit.get(),
        Err(error) => {
            let mut r = error.into_inner();
            r.pending_terminal = Some(JobState::Failed);
            push_diagnostic(
                &mut r,
                JobDiagnosticCode::OwnershipFailure,
                "poisoned record before worker execution",
            );
            return;
        }
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let result = task(context)?;
        if result.retained_bytes()?.get() > payload_limit {
            return Err(JobError::Limit("worker result bytes"));
        }
        Ok::<_, JobError>(Arc::new(result))
    }));
    let (payload, failure) = match outcome {
        Ok(Ok(result)) => (Some(result), None),
        Ok(Err(error)) => (None, Some(error)),
        Err(_) => (None, Some(JobError::WorkerPanic)),
    };
    let mut r = match record.lock() {
        Ok(r) => r,
        Err(error) => {
            let mut r = error.into_inner();
            r.pending_terminal = Some(JobState::Failed);
            push_diagnostic(
                &mut r,
                JobDiagnosticCode::OwnershipFailure,
                "poisoned record after supervised work",
            );
            return;
        }
    };
    let publishing = r.observation.state == JobState::Publishing;
    if r.observation.cancel_requested && !publishing {
        r.observation.state = JobState::Discarding;
    }
    let mut success = payload.is_some();
    match failure {
        Some(JobError::Cancelled) if r.observation.cancel_requested && !publishing => {}
        Some(error) => push_worker_error(&mut r, &error),
        None => {}
    }
    if success
        && !r.outputs.is_empty()
        && !(publishing
            && r.observation.publications.iter().all(|p| {
                p.outcome == PublicationOutcome::Published
                    && matches!(p.durability, None | Some(PublicationDurability::Synced))
            }))
    {
        push_diagnostic(
            &mut r,
            JobDiagnosticCode::IncompletePublication,
            "worker returned success without complete observed publication",
        );
        success = false;
    }
    let paths: Vec<_> = r
        .observation
        .temporaries
        .iter()
        .filter(|t| t.outcome == TemporaryOutcome::Owned)
        .map(|t| t.path.clone())
        .collect();
    drop(r);
    // Explicit cleanup, outside the record lock, after the host task unwound.
    let mut cleanup = Vec::new();
    for path in paths {
        let outcome = match std::fs::remove_file(&path) {
            Ok(()) => TemporaryOutcome::Removed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => TemporaryOutcome::Removed,
            Err(error) => TemporaryOutcome::CleanupFailed(bounded_message(&error.to_string())),
        };
        cleanup.push((path, outcome));
    }
    let mut r = match record.lock() {
        Ok(r) => r,
        Err(error) => {
            let mut r = error.into_inner();
            r.pending_terminal = Some(JobState::Failed);
            push_diagnostic(
                &mut r,
                JobDiagnosticCode::OwnershipFailure,
                "poisoned record while completing cleanup",
            );
            return;
        }
    };
    for (path, outcome) in cleanup {
        if let Some(fact) = r
            .observation
            .temporaries
            .iter_mut()
            .find(|t| t.path == path)
        {
            fact.outcome = outcome;
        }
    }
    let unresolved = r.observation.temporaries.iter().any(|t| {
        !matches!(
            t.outcome,
            TemporaryOutcome::Removed | TemporaryOutcome::NotCreated
        )
    });
    let cancelled = r.observation.cancel_requested && !publishing;
    if cancelled {
        r.observation.state = JobState::Discarding;
    }
    let mut terminal = if success && !unresolved && !cancelled {
        JobState::Succeeded
    } else if cancelled && !unresolved && r.observation.diagnostics.is_empty() {
        JobState::Cancelled
    } else {
        JobState::Failed
    };
    if terminal == JobState::Succeeded {
        if r.result.is_none() {
            r.result = payload.clone();
        } else {
            terminal = JobState::Failed;
            push_diagnostic(
                &mut r,
                JobDiagnosticCode::WorkerFailure,
                "worker returned success after retaining an explicit failure result",
            );
        }
    }
    r.pending_terminal = Some(terminal);
}

impl<L, O, R: JobMaterial> WorkerContext<L, O, R> {
    /// Preserve typed failure/partial-result metadata before returning Err.
    /// It does not publish success and is never a canonical mutation.
    pub fn retain_failure_result(&self, result: R) -> Result<(), JobError> {
        let bytes = result.retained_bytes()?;
        let payload = Arc::new(result);
        let mut r = self.record.lock().map_err(|_| JobError::Poisoned)?;
        check_cancellation(&mut r)?;
        if !matches!(
            r.observation.state,
            JobState::Running | JobState::Publishing
        ) || r.result.is_some()
        {
            return Err(JobError::State);
        }
        if bytes > r.payload_limit {
            return Err(JobError::Limit("failure result bytes"));
        }
        r.result = Some(Arc::clone(&payload));
        Ok(())
    }
}

/// A request becomes an observed cancellation at a bounded worker boundary.
fn check_cancellation<L, O, R>(r: &mut Record<L, O, R>) -> Result<(), JobError> {
    if r.observation.cancel_requested && r.observation.state != JobState::Publishing {
        r.observation.state = JobState::Discarding;
        Err(JobError::Cancelled)
    } else {
        Ok(())
    }
}
