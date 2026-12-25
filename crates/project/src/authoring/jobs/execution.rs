//! Cancel, dispatch and poll job workers.
use super::*;

impl<L: JobMaterial, O: JobMaterial, R: JobMaterial> JobRegistry<L, O, R> {
    pub fn cancel(&mut self, id: JobId) -> Result<CancelOutcome, JobError> {
        let entry = self.entries.get_mut(&id).ok_or_else(|| {
            if id.registry != self.identity || self.next.is_none_or(|last| id.ordinal > last) {
                JobError::Foreign
            } else {
                JobError::AlreadyReleased
            }
        })?;
        let mut r = entry.record.lock().map_err(|_| JobError::Poisoned)?;
        if r.observation.state == JobState::Publishing {
            return Ok(CancelOutcome::TooLate);
        }
        if r.observation.state.is_terminal() {
            return Ok(CancelOutcome::AlreadyTerminal);
        }
        // The supervised worker has fixed its outcome and released its source
        // work. Join may still be pending, but cancellation can no longer change
        // the payload classification or run its destructor on the host thread.
        if r.pending_terminal.is_some() {
            return Ok(CancelOutcome::TooLate);
        }
        r.observation.cancel_requested = true;
        if entry.task.take().is_some() {
            r.observation.state = JobState::Cancelled;
            r.observation.joined = true;
            terminal_token(&mut r);
        }
        Ok(CancelOutcome::Requested)
    }
    /// Spawn at most the admitted worker limit. Pending work remains owned here.
    pub fn dispatch(&mut self) -> Result<(), JobError> {
        self.dispatch_with(|run| {
            std::thread::Builder::new()
                .name("project-job".into())
                .spawn(run)
        })
    }
    pub(super) fn dispatch_with(
        &mut self,
        mut spawn: impl FnMut(Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>>,
    ) -> Result<(), JobError> {
        self.poll()?;
        if self.closing {
            return Err(JobError::Closing);
        }
        let mut active = self.entries.values().filter(|e| e.worker.is_some()).count();
        for entry in self.entries.values_mut() {
            if active >= self.limits.workers.get() {
                break;
            }
            let Some(task) = entry.task.take() else {
                continue;
            };
            let record = Arc::clone(&entry.record);
            {
                record
                    .lock()
                    .map_err(|_| JobError::Poisoned)?
                    .observation
                    .state = JobState::Running;
            }
            let context = WorkerContext {
                record: Arc::clone(&record),
            };
            match spawn(Box::new(move || worker::run(context, task))) {
                Ok(handle) => {
                    entry.worker = Some(handle);
                    active += 1;
                }
                Err(error) => {
                    let mut r = record.lock().map_err(|_| JobError::Poisoned)?;
                    r.observation.state = JobState::Failed;
                    r.observation.joined = true;
                    push_diagnostic(
                        &mut r,
                        JobDiagnosticCode::SpawnFailure,
                        &format!("worker spawn failed: {error}"),
                    );
                    terminal_token(&mut r);
                }
            }
        }
        Ok(())
    }
    /// Never join an unobserved-running thread. All result/lease custody remains.
    pub fn poll(&mut self) -> Result<(), JobError> {
        for entry in self.entries.values_mut() {
            if entry.worker.as_ref().is_some_and(JoinHandle::is_finished) {
                let Some(handle) = entry.worker.take() else {
                    continue;
                };
                let outcome = handle.join();
                let mut poisoned = false;
                let mut r = match entry.record.lock() {
                    Ok(r) => r,
                    Err(error) => {
                        poisoned = true;
                        let mut r = error.into_inner();
                        if r.observation.state == JobState::Publishing {
                            for fact in &mut r.observation.publications {
                                if fact.outcome != PublicationOutcome::Published {
                                    fact.outcome = PublicationOutcome::InFlight;
                                }
                            }
                        }
                        push_diagnostic(
                            &mut r,
                            JobDiagnosticCode::OwnershipFailure,
                            "joined worker left a poisoned record; publication requires explicit resolution",
                        );
                        r
                    }
                };
                r.observation.joined = true;
                let state = if outcome.is_err() || poisoned {
                    JobState::Failed
                } else {
                    r.pending_terminal.take().unwrap_or(JobState::Failed)
                };
                if outcome.is_err() {
                    push_diagnostic(
                        &mut r,
                        JobDiagnosticCode::WorkerPanic,
                        "supervisor observed worker failure",
                    );
                }
                // This cold owner publishes the only terminal result *after*
                // actual join, including failure of a host result destructor.
                r.observation.state = state;
                terminal_token(&mut r);
                drop(r);
                if poisoned {
                    entry.record.clear_poison();
                }
            }
        }
        Ok(())
    }
}

pub(super) fn bounded_message(value: &str) -> String {
    if value.len() <= 512 {
        return value.to_owned();
    }
    let mut end = 480;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [message truncated]", &value[..end])
}
pub(super) fn push_diagnostic<L, O, R>(
    r: &mut Record<L, O, R>,
    code: JobDiagnosticCode,
    message: &str,
) {
    // At most the worker outcome plus its supervisor join outcome; per-artifact
    // failures remain in the bounded custody/publication journal.
    r.observation.diagnostics.push(JobDiagnostic {
        code,
        stage: r
            .observation
            .progress
            .as_ref()
            .map(|progress| progress.stage),
        message: bounded_message(message),
    });
}
pub(super) fn push_worker_error<L, O, R>(r: &mut Record<L, O, R>, error: &JobError) {
    let stage = match error {
        JobError::Execution { stage, .. } => Some(*stage),
        _ => r
            .observation
            .progress
            .as_ref()
            .map(|progress| progress.stage),
    };
    r.observation.diagnostics.push(JobDiagnostic {
        code: error_code(error),
        stage,
        message: bounded_message(&error.to_string()),
    });
}
fn error_code(error: &JobError) -> JobDiagnosticCode {
    match error {
        JobError::Limit(_) => JobDiagnosticCode::ResourceLimit,
        JobError::Io(_) => JobDiagnosticCode::Io,
        JobError::Poisoned => JobDiagnosticCode::OwnershipFailure,
        JobError::WorkerPanic => JobDiagnosticCode::WorkerPanic,
        JobError::Cancelled => JobDiagnosticCode::Cancellation,
        _ => JobDiagnosticCode::WorkerFailure,
    }
}
