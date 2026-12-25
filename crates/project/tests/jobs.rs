//! Actual supervised cold workers, actual I/O and observable race barriers.
#[path = "support/note_rack_fixture.rs"]
mod fixture;
use perty_project::{
    authoring::{
        application::ApplicationService,
        jobs::*,
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    document::TrackMetadata,
    values::ProjectColor,
};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};

type Gate = Arc<(Mutex<bool>, Condvar)>;
struct Options {
    started: mpsc::SyncSender<()>,
    gate: Gate,
    mode: Mode,
    output: Option<PathBuf>,
    temp: Option<PathBuf>,
}
#[derive(Clone, Copy)]
enum Mode {
    ExecutionFailure,
    Capture,
    BeforePublication,
    AfterPublication,
    CleanupFailure,
    PanicPublication,
    PanicDurability,
    FailedDurability,
    ProgressBoundary,
    PrepareBoundary,
    FailureResultBoundary,
    DetailsBoundary,
}
impl JobMaterial for Options {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        Ok(JobBytes::new(
            256 + self.output.as_ref().map_or(0, |p| p.as_os_str().len())
                + self.temp.as_ref().map_or(0, |p| p.as_os_str().len()),
        ))
    }
}
struct Value(usize);
impl JobMaterial for Value {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        Ok(JobBytes::new(size_of::<Self>()))
    }
}
fn limits() -> JobLimits {
    JobLimits {
        records: JobCount::new(2),
        queued: JobCount::new(2),
        workers: JobCount::new(1),
        captured_bytes: JobBytes::new(1_000_000),
        result_bytes: JobBytes::new(1_000_000),
        items_per_job: WorkCount::new(8),
        frames_per_job: WorkCount::new(1000),
        artifacts_per_job: JobCount::new(4),
        path_bytes: JobBytes::new(1024),
    }
}
fn service() -> ApplicationService<()> {
    let (data, assets) = fixture::fixture();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(data, assets)
        .unwrap();
    ApplicationService::new(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                operations: OperationCount::new(8),
                document_bytes: DocumentByteCount::new(1_000_000),
                history_units: HistoryUnitCount::new(16),
                history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
                restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(
                    1 << 30,
                ),
                retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
                preparation_bytes: PreparationByteCount::new(4_000_000),
                copy_entities: perty_project::authoring::copy::CopyEntityCount::new(1024),
                copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(1024),
            },
        )
        .unwrap(),
    )
}
type Registry = JobRegistry<(), Options, Value>;
type Context = WorkerContext<(), Options, Value>;
fn make_request(
    mode: Mode,
    output: Option<PathBuf>,
    temp: Option<PathBuf>,
) -> (JobRequest<Options>, mpsc::Receiver<()>, Gate) {
    let (started, rx) = mpsc::sync_channel(1);
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let outputs = output.iter().cloned().collect();
    (
        JobRequest {
            options: Options {
                started,
                gate: Arc::clone(&gate),
                mode,
                output,
                temp,
            },
            result_reservation: JobBytes::new(128),
            items: WorkCount::new(1),
            frames: WorkCount::new(256),
            outputs,
        },
        rx,
        gate,
    )
}
fn pause(options: &Options) -> Result<(), JobError> {
    options
        .started
        .send(())
        .map_err(|e| JobError::Preparation(e.to_string()))?;
    let ready = options.gate.0.lock().map_err(|_| JobError::Poisoned)?;
    let (ready, timeout) = options
        .gate
        .1
        .wait_timeout_while(ready, Duration::from_secs(5), |v| !*v)
        .map_err(|_| JobError::Poisoned)?;
    if !*ready || timeout.timed_out() {
        return Err(JobError::Preparation("test gate timeout".into()));
    }
    Ok(())
}
fn release(gate: &Gate) {
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
}
fn worker(ctx: Context) -> Result<Value, JobError> {
    let options = ctx.options()?;
    if matches!(options.mode, Mode::ExecutionFailure) {
        ctx.progress(JobProgress {
            stage: JobStage::Rendering,
            unit: WorkUnit::Frames,
            completed: WorkCount::new(0),
            total: Some(WorkCount::new(256)),
        })?;
        return Err(JobError::Execution {
            stage: JobStage::Analysis,
            message: "analysis failed after rendering".into(),
        });
    }
    if matches!(
        options.mode,
        Mode::ProgressBoundary | Mode::PrepareBoundary | Mode::FailureResultBoundary
    ) {
        pause(&options)?;
        match options.mode {
            Mode::ProgressBoundary => ctx.progress(JobProgress {
                stage: JobStage::Analysis,
                unit: WorkUnit::Items,
                completed: WorkCount::new(1),
                total: Some(WorkCount::new(1)),
            })?,
            Mode::PrepareBoundary => ctx.outputs_prepared(&[])?,
            Mode::FailureResultBoundary => ctx.retain_failure_result(Value(2))?,
            _ => return Err(JobError::State),
        }
        return Ok(Value(1));
    }
    if matches!(options.mode, Mode::Capture) {
        pause(&options)?;
        ctx.checkpoint()?;
        let capture = ctx.capture()?;
        let JobCapture::Canonical(snapshot) = capture.as_ref() else {
            return Err(JobError::State);
        };
        return Ok(Value(snapshot.document().data().tracks.len()));
    }
    let outputs = ctx.outputs()?;
    let output = outputs.first().ok_or(JobError::State)?;
    let temp = output.with_file_name(
        options
            .temp
            .as_ref()
            .and_then(|path| path.file_name())
            .ok_or(JobError::State)?,
    );
    let temp = &temp;
    let mut file = ctx.create_temporary(temp.clone())?;
    file.write_all(b"new finalized output")?;
    file.sync_all()?;
    drop(file);
    if matches!(options.mode, Mode::CleanupFailure) {
        std::fs::remove_file(temp)?;
        std::fs::create_dir(temp)?;
        return Err(JobError::Preparation(
            "real removal will fail on owned directory".into(),
        ));
    }
    ctx.outputs_prepared(std::slice::from_ref(output))?;
    use sha2::Digest;
    let bytes = std::fs::read(temp)?;
    if matches!(options.mode, Mode::DetailsBoundary) {
        pause(&options)?;
    }
    ctx.output_details(
        output,
        OutputDigest::from_sha256(sha2::Sha256::digest(&bytes).into()),
        JobBytes::new(bytes.len()),
    )?;
    if matches!(options.mode, Mode::BeforePublication) {
        pause(&options)?;
    }
    ctx.begin_publication()?;
    if matches!(options.mode, Mode::AfterPublication) {
        pause(&options)?;
    }
    ctx.publication_started(output)?;
    std::fs::rename(temp, output)?;
    if matches!(options.mode, Mode::PanicPublication) {
        panic!("after actual rename before observation")
    }
    ctx.temporary_published(temp)?;
    ctx.publication_observed(output, PublicationOutcome::Published)?;
    if matches!(options.mode, Mode::PanicDurability | Mode::FailedDurability) {
        ctx.publication_durability_started(output)?;
        if matches!(options.mode, Mode::PanicDurability) {
            panic!("after replacement before directory durability observation");
        }
        let error = std::fs::File::open(output.join("not-a-directory")).unwrap_err();
        ctx.publication_durability_observed(
            output,
            PublicationDurability::Failed(error.to_string()),
        )?;
        return Err(JobError::Io(error));
    }
    Ok(Value(1))
}
fn finish(registry: &mut Registry, id: JobId) -> JobObservation {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        registry.poll().unwrap();
        let observation = registry.status(id).unwrap();
        if observation.joined {
            return observation;
        }
        assert!(Instant::now() < end, "real worker failed to join");
        std::thread::yield_now();
    }
}
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes).unwrap();
        let path =
            std::env::temp_dir().join(format!("pertylizer-job-test-{}", u64::from_le_bytes(bytes)));
        std::fs::create_dir(&path).unwrap();
        Self(std::fs::canonicalize(path).unwrap())
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn real_worker_pins_canonical_input_across_service_edit_and_retains_until_exact_release() {
    let mut service = service();
    let original = service.read().snapshot().clone();
    let mut jobs = Registry::new(limits(), &[]).unwrap();
    let (request, rx, gate) = make_request(Mode::Capture, None, None);
    let id = jobs
        .admit_canonical(&service, original.revision().expected(), request, worker)
        .unwrap();
    jobs.dispatch().unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let result = service
        .execute(
            original.revision().expected(),
            AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Automation {
                metadata: TrackMetadata {
                    name: "later".into(),
                    description: String::new(),
                    color: ProjectColor::new([0; 4]),
                },
                enabled: true,
                target: None,
            })),
        )
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
    let edited = service.read().snapshot().clone();
    let (second, second_started, second_gate) = make_request(Mode::Capture, None, None);
    let second_id = jobs
        .admit_canonical(&service, edited.revision().expected(), second, worker)
        .unwrap();
    jobs.dispatch().unwrap();
    assert_eq!(jobs.status(second_id).unwrap().state, JobState::Queued);
    let newer_operation = service
        .execute(
            edited.revision().expected(),
            AtomicEdit::single(ProjectOperation::CreateTrack(CreateTrack::Automation {
                metadata: TrackMetadata {
                    name: "newer than both jobs".into(),
                    description: String::new(),
                    color: ProjectColor::new([0; 4]),
                },
                enabled: true,
                target: None,
            })),
        )
        .unwrap();
    assert_eq!(
        newer_operation.operation().effect(),
        OperationEffect::Complete
    );
    let newest = service.read().snapshot().clone();
    release(&gate);
    let observed = finish(&mut jobs, id);
    assert_eq!(
        observed.input,
        InputIdentity::Canonical(original.revision())
    );
    assert_eq!(observed.state, JobState::Succeeded);
    assert_eq!(
        jobs.result(id).unwrap().payload.unwrap().0,
        original.document().data().tracks.len()
    );
    jobs.dispatch().unwrap();
    second_started.recv_timeout(Duration::from_secs(5)).unwrap();
    release(&second_gate);
    let second_result = finish(&mut jobs, second_id);
    assert_eq!(
        second_result.input,
        InputIdentity::Canonical(edited.revision())
    );
    assert_eq!(
        jobs.result(second_id).unwrap().payload.unwrap().0,
        edited.document().data().tracks.len()
    );
    assert_eq!(service.read().snapshot().revision(), newest.revision());
    assert_eq!(service.history().len(), 2);
    assert!(matches!(jobs.close().unwrap(), CloseResult::NotReady(_)));
    jobs.forget(observed.token.unwrap()).unwrap();
    assert!(matches!(
        jobs.forget(observed.token.unwrap()),
        Err(JobError::AlreadyReleased)
    ));
    jobs.forget(second_result.token.unwrap()).unwrap();
    assert!(matches!(jobs.close().unwrap(), CloseResult::Ready));
}

#[test]
fn exported_capture_options_and_result_keep_their_registry_byte_charges_until_released() {
    let service = service();
    let mut bound = limits();
    bound.records = JobCount::new(1);
    let mut jobs = Registry::new(bound, &[]).unwrap();
    let (request, rx, gate) = make_request(Mode::Capture, None, None);
    let id = jobs
        .admit_canonical(
            &service,
            service.read().snapshot().revision().expected(),
            request,
            worker,
        )
        .unwrap();
    let capture = jobs.captured(id).unwrap();
    jobs.dispatch().unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    release(&gate);
    let observation = finish(&mut jobs, id);
    let result = jobs.result(id).unwrap();
    let token = observation.token.unwrap();
    assert!(matches!(jobs.forget(token), Err(JobError::NotReady)));
    drop(capture);
    assert!(matches!(jobs.forget(token), Err(JobError::NotReady)));
    let weak_result = Arc::downgrade(result.payload.as_ref().unwrap());
    drop(result);
    assert!(matches!(jobs.forget(token), Err(JobError::NotReady)));
    assert!(weak_result.upgrade().is_some());
    drop(weak_result);
    jobs.forget(token).unwrap();
    let (request, _rx, _gate) = make_request(Mode::Capture, None, None);
    let _next = jobs
        .admit_canonical(
            &service,
            service.read().snapshot().revision().expected(),
            request,
            worker,
        )
        .unwrap();
}

#[test]
fn cancellation_at_each_worker_boundary_stays_cancelled_and_cleans_real_temporaries() {
    for mode in [
        Mode::ProgressBoundary,
        Mode::PrepareBoundary,
        Mode::FailureResultBoundary,
        Mode::DetailsBoundary,
    ] {
        let directory = Directory::new();
        let output = directory.0.join("out.wav");
        let temp = directory.0.join("out.tmp");
        std::fs::write(&output, b"older output").unwrap();
        let files = matches!(mode, Mode::DetailsBoundary);
        let (request, rx, gate) = make_request(
            mode,
            files.then(|| output.clone()),
            files.then(|| temp.clone()),
        );
        let service = service();
        let mut jobs = Registry::new(limits(), &[]).unwrap();
        let id = jobs
            .admit_canonical(
                &service,
                service.read().snapshot().revision().expected(),
                request,
                worker,
            )
            .unwrap();
        jobs.dispatch().unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(jobs.cancel(id).unwrap(), CancelOutcome::Requested);
        assert_eq!(jobs.status(id).unwrap().state, JobState::Running);
        release(&gate);
        let result = finish(&mut jobs, id);
        assert_eq!(result.state, JobState::Cancelled);
        assert!(result.diagnostics.is_empty());
        assert!(
            result
                .temporaries
                .iter()
                .all(|t| t.outcome == TemporaryOutcome::Removed)
        );
        assert_eq!(std::fs::read(&output).unwrap(), b"older output");
        assert!(!temp.exists());
        jobs.forget(result.token.unwrap()).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn worker_uses_admitted_paths_when_requested_output_parent_is_a_symlink() {
    let directory = Directory::new();
    let real = directory.0.join("real");
    let alias = directory.0.join("alias");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let output = alias.join("out.wav");
    let temp = alias.join("out.tmp");
    let service = service();
    let mut jobs = Registry::new(limits(), &[]).unwrap();
    let (request, rx, gate) = make_request(Mode::BeforePublication, Some(output), Some(temp));
    let id = jobs
        .admit_canonical(
            &service,
            service.read().snapshot().revision().expected(),
            request,
            worker,
        )
        .unwrap();
    jobs.dispatch().unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    release(&gate);
    let observation = finish(&mut jobs, id);
    assert_eq!(observation.state, JobState::Succeeded);
    assert_eq!(observation.publications[0].path, real.join("out.wav"));
    assert_eq!(
        std::fs::read(real.join("out.wav")).unwrap(),
        b"new finalized output"
    );
    jobs.forget(observation.token.unwrap()).unwrap();
}

#[test]
fn actual_publication_barriers_order_cancel_and_hold_destination_lease_through_result_release() {
    for after in [false, true] {
        let dir = Directory::new();
        let output = dir.0.join("output.wav");
        let temp = dir.0.join("owned.tmp");
        std::fs::write(&output, b"previous").unwrap();
        let service = service();
        let mut jobs = Registry::new(limits(), &[]).unwrap();
        let (request, rx, gate) = make_request(
            if after {
                Mode::AfterPublication
            } else {
                Mode::BeforePublication
            },
            Some(output.clone()),
            Some(temp.clone()),
        );
        let id = jobs
            .admit_canonical(
                &service,
                service.read().snapshot().revision().expected(),
                request,
                worker,
            )
            .unwrap();
        jobs.dispatch().unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            jobs.cancel(id).unwrap(),
            if after {
                CancelOutcome::TooLate
            } else {
                CancelOutcome::Requested
            }
        );
        release(&gate);
        let observed = finish(&mut jobs, id);
        assert_eq!(
            observed.state,
            if after {
                JobState::Succeeded
            } else {
                JobState::Cancelled
            }
        );
        assert_eq!(
            std::fs::read(&output).unwrap(),
            if after {
                b"new finalized output".as_slice()
            } else {
                b"previous".as_slice()
            }
        );
        assert!(!temp.exists());
        let (another, _, _) = make_request(Mode::Capture, Some(output.clone()), Some(temp.clone()));
        assert!(matches!(
            jobs.admit_canonical(
                &service,
                service.read().snapshot().revision().expected(),
                another,
                worker
            ),
            Err(JobError::Limit("global destination lease"))
        ));
        jobs.forget(observed.token.unwrap()).unwrap();
        let (another, _, gate) = make_request(Mode::Capture, Some(output), Some(temp));
        let next = jobs
            .admit_canonical(
                &service,
                service.read().snapshot().revision().expected(),
                another,
                worker,
            )
            .unwrap();
        assert!(next.ordinal() > id.ordinal());
        jobs.cancel(next).unwrap();
        release(&gate);
        jobs.forget(jobs.status(next).unwrap().token.unwrap())
            .unwrap();
    }
}

#[test]
fn failed_cleanup_and_unobserved_real_rename_require_explicit_exact_resolution() {
    for mode in [
        Mode::CleanupFailure,
        Mode::PanicPublication,
        Mode::PanicDurability,
    ] {
        let dir = Directory::new();
        let output = dir.0.join("output.wav");
        let temp = dir.0.join("owned.tmp");
        std::fs::write(&output, b"previous").unwrap();
        let service = service();
        let mut jobs = Registry::new(limits(), &[]).unwrap();
        let (request, _, _) = make_request(mode, Some(output.clone()), Some(temp.clone()));
        let id = jobs
            .admit_canonical(
                &service,
                service.read().snapshot().revision().expected(),
                request,
                worker,
            )
            .unwrap();
        jobs.dispatch().unwrap();
        let observation = finish(&mut jobs, id);
        assert_eq!(observation.state, JobState::Failed);
        let token = observation.token.unwrap();
        assert!(matches!(jobs.forget(token), Err(JobError::NotReady)));
        let (facts, unknown) = if matches!(mode, Mode::CleanupFailure) {
            assert_eq!(std::fs::read(&output).unwrap(), b"previous");
            let actual = observation.temporaries[0].outcome.clone();
            assert!(matches!(actual, TemporaryOutcome::CleanupFailed(_)));
            (
                vec![Resolution {
                    temporary: temp.clone(),
                    disposition: CustodyDisposition::Abandoned {
                        presence: Presence::KnownPresent,
                        acknowledged_outcome: actual,
                    },
                }],
                false,
            )
        } else {
            assert_eq!(std::fs::read(&output).unwrap(), b"new finalized output");
            assert!(observation.publications.iter().any(|p| {
                if matches!(mode, Mode::PanicDurability) {
                    p.outcome == PublicationOutcome::Published
                        && p.durability == Some(PublicationDurability::InFlight)
                } else {
                    p.outcome == PublicationOutcome::InFlight
                }
            }));
            (vec![], true)
        };
        let resolved = jobs.resolve(token, facts, unknown).unwrap();
        assert!(matches!(
            jobs.forget(token),
            Err(JobError::StaleAcknowledgement)
        ));
        assert_eq!(jobs.status(id).unwrap().state, JobState::Failed);
        jobs.forget(resolved).unwrap();
        assert!(matches!(jobs.close().unwrap(), CloseResult::Ready));
    }
}

#[test]
fn finite_retention_and_nonblocking_close_keep_real_running_worker_custody() {
    let service = service();
    let original = service.read().snapshot().clone();
    let mut jobs = Registry::new(limits(), &[]).unwrap();
    let (one, started, gate) = make_request(Mode::Capture, None, None);
    let first = jobs
        .admit_canonical(&service, original.revision().expected(), one, worker)
        .unwrap();
    let (two, _, _) = make_request(Mode::Capture, None, None);
    let second = jobs
        .admit_canonical(&service, original.revision().expected(), two, worker)
        .unwrap();
    let (three, _, _) = make_request(Mode::Capture, None, None);
    assert!(matches!(
        jobs.admit_canonical(&service, original.revision().expected(), three, worker),
        Err(JobError::Limit("records/queue"))
    ));
    jobs.cancel(second).unwrap();
    let (still_full, _, _) = make_request(Mode::Capture, None, None);
    assert!(matches!(
        jobs.admit_canonical(&service, original.revision().expected(), still_full, worker),
        Err(JobError::Limit("records/queue"))
    ));
    jobs.forget(jobs.status(second).unwrap().token.unwrap())
        .unwrap();
    let (retry, _, _) = make_request(Mode::Capture, None, None);
    let third = jobs
        .admit_canonical(&service, original.revision().expected(), retry, worker)
        .unwrap();
    assert!(third.ordinal() > second.ordinal());
    jobs.dispatch().unwrap();
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    let before = Instant::now();
    let CloseResult::NotReady(inventory) = jobs.close().unwrap() else {
        panic!("running worker must retain close inventory")
    };
    assert!(before.elapsed() < Duration::from_secs(1));
    assert_eq!(inventory.len(), 2);
    assert!(!jobs.status(first).unwrap().joined);
    assert_eq!(jobs.status(third).unwrap().state, JobState::Cancelled);
    release(&gate);
    let finished = finish(&mut jobs, first);
    assert_eq!(finished.state, JobState::Cancelled);
    jobs.forget(finished.token.unwrap()).unwrap();
    jobs.forget(jobs.status(third).unwrap().token.unwrap())
        .unwrap();
    assert!(matches!(jobs.close().unwrap(), CloseResult::Ready));
    assert_eq!(service.read().snapshot().revision(), original.revision());
    assert!(service.history().is_empty());
}

#[test]
fn typed_failure_stage_survives_different_last_progress_stage() {
    let mut registry = Registry::new(limits(), &[]).unwrap();
    let service = service();
    let (request, _, _) = make_request(Mode::ExecutionFailure, None, None);
    let id = registry
        .admit_canonical(
            &service,
            service.read().snapshot().revision().expected(),
            request,
            worker,
        )
        .unwrap();
    registry.dispatch().unwrap();
    let observation = finish(&mut registry, id);
    assert_eq!(observation.state, JobState::Failed);
    assert_eq!(observation.progress.unwrap().stage, JobStage::Rendering);
    assert_eq!(observation.diagnostics[0].stage, Some(JobStage::Analysis));
    assert!(
        observation.diagnostics[0]
            .message
            .contains("analysis failed")
    );
    registry.forget(observation.token.unwrap()).unwrap();
}

#[test]
fn failed_directory_durability_keeps_known_replaced_artifact_and_failed_result() {
    let directory = Directory::new();
    let output = directory.0.join("output.wav");
    let temporary = directory.0.join("owned.tmp");
    std::fs::write(&output, b"previous").unwrap();
    let service = service();
    let mut jobs = Registry::new(limits(), &[]).unwrap();
    let (request, _, _) = make_request(
        Mode::FailedDurability,
        Some(output.clone()),
        Some(temporary),
    );
    let id = jobs
        .admit_canonical(
            &service,
            service.read().snapshot().revision().expected(),
            request,
            worker,
        )
        .unwrap();
    jobs.dispatch().unwrap();
    let observation = finish(&mut jobs, id);
    assert_eq!(observation.state, JobState::Failed);
    assert_eq!(std::fs::read(output).unwrap(), b"new finalized output");
    assert_eq!(
        observation.publications[0].outcome,
        PublicationOutcome::Published
    );
    assert!(matches!(
        observation.publications[0].durability,
        Some(PublicationDurability::Failed(_))
    ));
    assert!(observation.publications[0].prepared_digest.is_some());
    assert_eq!(
        observation.temporaries[0].outcome,
        TemporaryOutcome::Removed
    );
    assert_eq!(jobs.cancel(id).unwrap(), CancelOutcome::AlreadyTerminal);
    jobs.forget(observation.token.unwrap()).unwrap();
}

fn immediate(_: Context) -> Result<Value, JobError> {
    Ok(Value(7))
}
fn bad_progress(ctx: Context) -> Result<Value, JobError> {
    ctx.progress(JobProgress {
        stage: JobStage::Rendering,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(257),
        total: Some(WorkCount::new(257)),
    })?;
    Ok(Value(1))
}
#[test]
fn result_and_whole_job_work_bounds_fail_truthfully_and_allow_healthy_retry() {
    let service = service();
    let base = service.read().snapshot().revision();
    let mut jobs = Registry::new(limits(), &[]).unwrap();
    let (mut too_much, _, _) = make_request(Mode::Capture, None, None);
    too_much.frames = WorkCount::new(1001);
    assert!(matches!(
        jobs.admit_canonical(&service, base.expected(), too_much, immediate),
        Err(JobError::Limit("aggregate work"))
    ));
    for progress in [false, true] {
        let (mut request, _, _) = make_request(Mode::Capture, None, None);
        if !progress {
            request.result_reservation = JobBytes::new(0)
        }
        let id = jobs
            .admit_canonical(
                &service,
                base.expected(),
                request,
                if progress { bad_progress } else { immediate },
            )
            .unwrap();
        jobs.dispatch().unwrap();
        let failed = finish(&mut jobs, id);
        assert_eq!(failed.state, JobState::Failed);
        assert!(
            failed
                .diagnostics
                .iter()
                .any(|d| d.code == JobDiagnosticCode::ResourceLimit)
        );
        jobs.forget(failed.token.unwrap()).unwrap();
    }
    let (request, _, _) = make_request(Mode::Capture, None, None);
    let id = jobs
        .admit_canonical(&service, base.expected(), request, immediate)
        .unwrap();
    jobs.dispatch().unwrap();
    let success = finish(&mut jobs, id);
    assert_eq!(success.state, JobState::Succeeded);
    assert_eq!(jobs.result(id).unwrap().payload.unwrap().0, 7);
    jobs.forget(success.token.unwrap()).unwrap();
}
