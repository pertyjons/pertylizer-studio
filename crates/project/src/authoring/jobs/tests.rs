use super::*;
use crate::authoring::revision::{OpenInstanceCount, OpenInstanceRegistry};

fn snapshot() -> ProjectSnapshot {
    let (document, assets) = crate::canonical_test_fixture::fixture();
    OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(document, assets)
        .unwrap()
        .snapshot()
}
fn work(_: WorkerContext<(), ()>) -> Result<(), JobError> {
    Ok(())
}
fn request() -> JobRequest<()> {
    JobRequest {
        options: (),
        result_reservation: JobBytes::new(1),
        items: WorkCount::new(0),
        frames: WorkCount::new(0),
        outputs: Vec::new(),
    }
}
#[test]
fn cancellation_after_worker_outcome_is_fixed_is_too_late_before_join() {
    let limits = JobLimits {
        records: JobCount::new(1),
        queued: JobCount::new(1),
        workers: JobCount::new(1),
        captured_bytes: JobBytes::new(1024),
        result_bytes: JobBytes::new(1_000_000),
        items_per_job: WorkCount::new(0),
        frames_per_job: WorkCount::new(0),
        artifacts_per_job: JobCount::new(0),
        path_bytes: JobBytes::new(64),
    };
    let mut registry = JobRegistry::<(), ()>::new(limits, &[]).unwrap();
    let id = registry
        .admit(snapshot(), JobBytes::new(1), request(), work)
        .unwrap();
    registry.dispatch().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !registry
        .entry(id)
        .unwrap()
        .worker
        .as_ref()
        .unwrap()
        .is_finished()
    {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(!registry.status(id).unwrap().state.is_terminal());
    assert_eq!(registry.cancel(id).unwrap(), CancelOutcome::TooLate);
    registry.poll().unwrap();
    let result = registry.result(id).unwrap();
    assert_eq!(result.observation.state, JobState::Succeeded);
    assert!(result.payload.is_some());
    let token = result.observation.token.unwrap();
    drop(result);
    registry.forget(token).unwrap();
}
#[test]
fn failed_spawn_retains_terminal_result_and_releases_worker_permit_for_healthy_retry() {
    let limits = JobLimits {
        records: JobCount::new(1),
        queued: JobCount::new(1),
        workers: JobCount::new(1),
        captured_bytes: JobBytes::new(1024),
        result_bytes: JobBytes::new(1_000_000),
        items_per_job: WorkCount::new(0),
        frames_per_job: WorkCount::new(0),
        artifacts_per_job: JobCount::new(0),
        path_bytes: JobBytes::new(64),
    };
    let mut registry = JobRegistry::<(), ()>::new(limits, &[]).unwrap();
    let failed = registry
        .admit(snapshot(), JobBytes::new(1), request(), work)
        .unwrap();
    registry
        .dispatch_with(|_| Err(std::io::Error::other("injected spawn refusal")))
        .unwrap();
    let observation = registry.status(failed).unwrap();
    assert_eq!(observation.state, JobState::Failed);
    assert!(observation.joined);
    assert_eq!(
        observation.diagnostics[0].code,
        JobDiagnosticCode::SpawnFailure
    );
    registry.forget(observation.token.unwrap()).unwrap();
    let next = registry
        .admit(snapshot(), JobBytes::new(1), request(), work)
        .unwrap();
    registry.dispatch().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        registry.poll().unwrap();
        if registry.status(next).unwrap().joined {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let observation = registry.status(next).unwrap();
    assert_eq!(observation.state, JobState::Succeeded);
    registry.forget(observation.token.unwrap()).unwrap();
}

struct DropResult {
    panic_on_drop: bool,
}
impl JobMaterial for DropResult {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        Ok(JobBytes::new(1))
    }
}
impl Drop for DropResult {
    fn drop(&mut self) {
        assert!(!self.panic_on_drop, "actual host payload destructor panic");
    }
}
fn late_destructor(ctx: WorkerContext<(), DropResult>) -> Result<DropResult, JobError> {
    ctx.retain_failure_result(DropResult {
        panic_on_drop: false,
    })?;
    Ok(DropResult {
        panic_on_drop: true,
    })
}
#[test]
fn only_actual_join_publishes_terminal_including_late_host_destructor_panic() {
    let limits = JobLimits {
        records: JobCount::new(1),
        queued: JobCount::new(1),
        workers: JobCount::new(1),
        captured_bytes: JobBytes::new(1024),
        result_bytes: JobBytes::new(1_000_000),
        items_per_job: WorkCount::new(0),
        frames_per_job: WorkCount::new(0),
        artifacts_per_job: JobCount::new(0),
        path_bytes: JobBytes::new(64),
    };
    let mut registry = JobRegistry::<(), DropResult>::new(limits, &[]).unwrap();
    let id = registry
        .admit(snapshot(), JobBytes::new(1), request(), late_destructor)
        .unwrap();
    registry.dispatch().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if registry
            .entry(id)
            .unwrap()
            .worker
            .as_ref()
            .unwrap()
            .is_finished()
        {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(!registry.status(id).unwrap().state.is_terminal());
    assert!(registry.status(id).unwrap().token.is_none());
    assert!(matches!(registry.result(id), Err(JobError::NotReady)));
    registry.poll().unwrap();
    let result = registry.status(id).unwrap();
    assert_eq!(result.state, JobState::Failed);
    assert!(result.joined);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == JobDiagnosticCode::WorkerPanic)
    );
    registry.poll().unwrap();
    assert_eq!(registry.status(id).unwrap().diagnostics, result.diagnostics);
    registry.forget(result.token.unwrap()).unwrap();
}
